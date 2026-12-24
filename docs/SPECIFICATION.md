MASTER DEVELOPMENT PROMPT — PROFESSIONAL PHOTO EDITING AND PHOTOGRAPHY SUITE
1. Mission
Act as a principal Rust software engineer, GPU programming specialist, computational photography engineer, image processing specialist, UI/UX designer, QA engineer, and release engineer.
Design, implement, test, optimize, and package a professional, fully native photo editing application that combines advanced raster image editing with professional RAW photography development and digital asset management.
The application should serve as an alternative to both Adobe Photoshop and Adobe Lightroom within a single integrated application.
Take inspiration from their functionality, editing conventions, and established workflows without directly copying proprietary interfaces, branding, icons, source code, or assets.
Create a distinct original product.
This is not a simple image viewer, basic photo editor, filter application, web frontend, or proof of concept.
Build a serious, extensible, performance-oriented software product.
Inspect the existing repository before making changes. Preserve existing project names, branding, and relevant functionality.
Do not stop after creating a development plan. Begin implementing the application.
2. Mandatory technology stack

* Rust as the primary programming language.
* Slint for the entire primary graphical user interface.
* WGPU for GPU rendering and compute workloads.
* WGSL for GPU shaders.
* SQLite for photo catalogs and asset management.
* Serde for serialization.
* Rayon for parallel image processing.
* Tokio or dedicated background workers for asynchronous operations.
* LibRaw or suitable maintained alternatives for camera RAW decoding.
* Little CMS and/or OpenColorIO for professional color management.
* Suitable maintained image codecs and image processing libraries.
* ONNX Runtime or another appropriate local inference backend for optional AI features.

Do not use:

* Electron.
* Tauri.
* Chromium.
* React.
* Vue.
* Embedded web applications for the main interface.

Verify actual dependency compatibility, licensing, maintenance status, and platform support before integration.
Pin compatible dependencies and maintain reproducible builds.
3. Application identity and design
Create an original professional desktop interface.
Design language

* AMOLED black default theme.
* Deep purple and violet accents.
* Compact professional controls.
* Original iconography.
* Minimal, restrained animation.
* High information density.
* Consistent typography.
* Subtle panel borders.
* Configurable accent colors.
* Light, dark, AMOLED, and custom themes.
* High-DPI support.
* High-refresh-rate responsiveness.
* Customizable workspaces.
* Configurable keyboard shortcuts.

Avoid oversized rounded cards, unnecessary gradients, mobile-style navigation, and generic web dashboard aesthetics.
The application should feel like serious professional creative software.
Main workspaces
Implement:

* Home.
* Library.
* RAW Develop.
* Image Studio.
* Retouching.
* Color Grading.
* Digital Painting.
* AI Studio.
* Batch Processing.
* File Converter.
* Export.
* Settings.

Allow users to resize, collapse, rearrange, and dock panels.
Support saved workspace configurations and fullscreen editing.
4. Unified Photoshop-style and Lightroom-style workflow
The application must provide two complementary editing systems.
Photography workflow
Designed for photographers managing and developing large collections of photographs.
Include:

* Photo catalogs.
* RAW development.
* Non-destructive adjustments.
* Presets.
* Photo organization.
* Batch editing.
* Ratings and labels.
* Lens correction.
* Export workflows.

Advanced image editing workflow
Designed for detailed image manipulation and graphic creation.
Include:

* Raster layers.
* Adjustment layers.
* Layer masks.
* Vector elements.
* Selections.
* Brushes.
* Retouching.
* Compositing.
* Typography.
* Filters.
* Advanced transformations.

Users must be able to switch between both workflows without exporting intermediate files.
Preserve original RAW files and development settings when opening a photograph in Image Studio.
Allow users to return to RAW adjustments without destructively discarding advanced edits.
Establish a shared non-destructive processing architecture.
5. Software architecture
Create a modular Cargo workspace.
Suggested structure:

```
project/
├── Cargo.toml
├── Cargo.lock
├── crates/
│   ├── app/
│   ├── ui/
│   ├── core/
│   ├── document/
│   ├── canvas/
│   ├── gpu/
│   ├── renderer/
│   ├── compositor/
│   ├── layers/
│   ├── masks/
│   ├── selections/
│   ├── brushes/
│   ├── vector/
│   ├── text/
│   ├── effects/
│   ├── color/
│   ├── raw/
│   ├── develop/
│   ├── catalog/
│   ├── metadata/
│   ├── retouch/
│   ├── ai/
│   ├── batch/
│   ├── converter/
│   ├── export/
│   ├── plugins/
│   ├── cache/
│   └── platform/
├── assets/
│   ├── icons/
│   ├── themes/
│   ├── shaders/
│   ├── brushes/
│   ├── presets/
│   └── profiles/
├── tests/
├── benchmarks/
├── packaging/
├── scripts/
├── docs/
└── .github/workflows/
```

Adjust the architecture where justified.
Separate UI state, document state, rendering, image processing, and persistence.
Use a command-based editing architecture.
Support undo and redo across all meaningful document operations.
Keep expensive operations off the UI thread.
6. Professional image canvas
Implement a GPU-accelerated image canvas supporting:

* Smooth zooming.
* Cursor-centered zoom.
* Panning.
* Canvas rotation.
* Pixel-perfect views.
* Fit-to-screen.
* Actual-size viewing.
* Multiple open documents.
* Tabbed documents.
* Split views.
* Before-and-after comparisons.
* Reference images.
* Rulers.
* Guides.
* Grids.
* Snapping.
* Transparency checkerboards.
* Configurable canvas backgrounds.
* Fullscreen editing.
* Navigator panel.
* Overscroll.
* Multiple artboards.

Support extremely large images through tiled rendering.
Avoid loading entire high-resolution documents into redundant GPU textures.
Implement tile caching, GPU texture pooling, and viewport-based rendering.
7. Image editing toolbar
Create a compact vertical professional editing toolbar using familiar image-editing conventions and original icons.
Include:
Navigation and transformation

* Move tool.
* Hand tool.
* Zoom tool.
* Rotate view tool.
* Crop tool.
* Perspective crop.
* Free transform.
* Distort.
* Skew.
* Warp.
* Perspective transform.

Selection tools

* Rectangular marquee.
* Elliptical marquee.
* Lasso.
* Polygonal lasso.
* Magnetic lasso.
* Magic wand.
* Quick selection.
* Object selection.
* Color range selection.
* Subject selection.

Painting tools

* Brush.
* Pencil.
* Eraser.
* Gradient.
* Paint bucket.
* Mixer brush.
* Smudge.
* Blur brush.
* Sharpen brush.

Retouching tools

* Clone stamp.
* Healing brush.
* Spot healing.
* Patch tool.
* Red-eye correction.
* Dodge.
* Burn.
* Sponge.
* Content-aware removal.

Graphics tools

* Text.
* Rectangle.
* Ellipse.
* Polygon.
* Line.
* Pen.
* Bezier paths.
* Shape builder.

Analysis tools

* Eyedropper.
* Color sampler.
* Measurement tool.

Support configurable shortcuts, tool groups, contextual options, tooltips, and brush previews.
Every enabled tool must be genuinely functional.
8. Professional layer system
Implement a complete non-destructive layer architecture.
Layer types

* Raster layers.
* Text layers.
* Vector layers.
* Adjustment layers.
* Fill layers.
* Gradient layers.
* Group layers.
* Embedded documents.
* Linked external assets.
* Procedural layers.
* Effect layers.
* RAW source layers.

Layer operations

* Create.
* Delete.
* Duplicate.
* Rename.
* Reorder.
* Group.
* Ungroup.
* Merge.
* Flatten.
* Rasterize.
* Lock.
* Hide.
* Isolate.
* Link.
* Apply clipping relationships.

Layer properties

* Opacity.
* Fill opacity.
* Blend mode.
* Position.
* Scale.
* Rotation.
* Masks.
* Effects.
* Clipping.
* Visibility.

Blend modes
Implement mathematically correct blend modes, including:

* Normal.
* Multiply.
* Screen.
* Overlay.
* Soft light.
* Hard light.
* Color dodge.
* Color burn.
* Linear dodge.
* Linear burn.
* Darken.
* Lighten.
* Difference.
* Exclusion.
* Hue.
* Saturation.
* Color.
* Luminosity.

Maintain consistent alpha compositing.
Clearly distinguish premultiplied and straight alpha.
Test blend modes against known mathematical reference outputs.
9. Masks and selections
Implement:

* Raster masks.
* Vector masks.
* Clipping masks.
* Group masks.
* Adjustment masks.
* Multiple masks where appropriate.
* Mask inversion.
* Mask feathering.
* Mask density.
* Mask expansion.
* Mask contraction.
* Mask refinement.
* Selection expansion.
* Selection contraction.
* Selection smoothing.
* Selection feathering.
* Color-based selections.
* Luminosity-based selections.
* Saved selections.
* Alpha channels.

Create an advanced selection and mask refinement workspace.
Support detailed edge refinement for hair, fur, translucent objects, and irregular boundaries.
Provide optional AI-assisted subject segmentation.
Allow users to manually correct AI-generated masks.
10. Brush and digital painting engine
Develop a high-performance brush engine.
Support:

* Pressure sensitivity.
* Tilt sensitivity.
* Drawing tablets.
* Brush size.
* Hardness.
* Opacity.
* Flow.
* Spacing.
* Scatter.
* Rotation.
* Jitter.
* Texture.
* Shape dynamics.
* Color dynamics.
* Stroke smoothing.
* Brush stabilization.
* Custom brush tips.
* Brush presets.
* Symmetry painting.
* Multiple symmetry axes.
* Smudge brushes.
* Mixer brushes.
* Pattern brushes.

Implement interpolation between input events to produce smooth strokes.
Avoid visible gaps during fast drawing.
Render strokes incrementally without recalculating the entire canvas.
Investigate Windows Ink, compatible tablet APIs, and Linux tablet support.
Support mouse input and pressure-sensitive devices.
Investigate importing compatible open brush formats. Do not promise full compatibility with undocumented proprietary formats.
11. Image retouching and restoration
Implement professional retouching features:

* Clone stamp.
* Healing brush.
* Spot healing.
* Color correction brushes.
* Blemish removal.
* Dust removal.
* Scratch removal.
* Red-eye correction.
* Frequency separation workflows.
* Dodge and burn.
* Skin tone correction.
* Local sharpening.
* Local smoothing.
* Noise reduction.
* Dehazing.
* Defringing.
* Perspective correction.
* Object removal.
* Background removal.
* Image restoration.

Develop non-destructive workflows wherever practical.
Allow users to apply retouching to separate layers.
Content-aware operations must use actual image processing or optional local AI models, not fake placeholder results.
12. Professional RAW photography engine
RAW photography development is a first-class feature.
Use a maintained RAW processing backend and dynamically discover supported camera formats.
Support available implementations of:

* DNG.
* CR2.
* CR3.
* NEF.
* NRW.
* ARW.
* RAF.
* ORF.
* RW2.
* PEF.
* SRW.
* RWL.
* X3F.
* Other supported camera RAW formats.

Do not claim universal camera compatibility without testing.
RAW processing pipeline
Implement:

* RAW decoding.
* Black-level correction.
* White-level handling.
* Demosaicing.
* White balance.
* Camera color profiles.
* Highlight recovery.
* Exposure compensation.
* Lens correction.
* Noise reduction.
* Color-space conversion.
* Tone mapping.
* Output color management.

Support Bayer and X-Trans processing where the backend permits.
Preserve camera metadata and original RAW data.
Use a high-precision internal processing representation, preferably floating-point linear-light data where appropriate.
Support 16-bit and 32-bit processing.
Do not automatically reduce every photograph to 8-bit RGB.
13. Lightroom-style Develop workspace
Build an original professional photo development interface.
Include the following adjustment groups.
Basic adjustments

* Exposure.
* Contrast.
* Highlights.
* Shadows.
* Whites.
* Blacks.
* Temperature.
* Tint.
* Saturation.
* Vibrance.
* Texture.
* Clarity.
* Dehaze.

Tone curves

* Parametric tone curves.
* Point curves.
* RGB curves.
* Individual red, green, and blue channels.
* Curve presets.

Color mixer

* Hue adjustments.
* Saturation adjustments.
* Luminance adjustments.
* Selective color.
* Targeted adjustment tools.

Color grading

* Shadow color wheel.
* Midtone color wheel.
* Highlight color wheel.
* Global color wheel.
* Balance.
* Blending.
* Split toning.
* LUT application.

Detail

* Sharpening.
* Radius.
* Detail.
* Masking.
* Luminance noise reduction.
* Color noise reduction.
* Hot pixel removal.

Optics

* Lens distortion correction.
* Chromatic aberration correction.
* Vignetting correction.
* Lens profile selection.
* Automatic correction where supported.

Investigate Lensfun integration.
Geometry

* Rotation.
* Straightening.
* Vertical perspective.
* Horizontal perspective.
* Aspect adjustment.
* Scale.
* Offset.
* Guided perspective correction.

Effects

* Grain.
* Vignette.
* Film emulation.
* Creative color profiles.

Calibration

* Camera profiles.
* Primary color adjustments.
* Shadow tint.
* Custom ICC profiles.

All adjustments must be non-destructive and reversible.
Provide real-time previews and responsive controls.
Store the processing parameters separately from original images.
14. Local photography adjustments
Implement selective photography editing through:

* Linear gradient masks.
* Radial gradient masks.
* Brush masks.
* Subject masks.
* Background masks.
* Sky masks.
* Color range masks.
* Luminance range masks.
* Object masks.
* Mask intersections.
* Mask subtraction.
* Mask combination.

Allow each mask to have its own development parameters.
Support selective exposure, sharpening, color grading, noise reduction, saturation, and other appropriate adjustments.
Provide clear mask overlays with customizable colors.
15. Professional photo library
Create a powerful local digital asset management system.
Use SQLite for catalog data.
Organization
Support:

* Multiple catalogs.
* Folder browsing.
* Collections.
* Smart collections.
* Collection groups.
* Albums.
* Favorites.
* Keywords.
* Tags.
* Color labels.
* Star ratings.
* Pick and reject flags.
* Photo stacks.
* Virtual copies.
* Duplicate detection.
* Import history.
* Recently edited photographs.

Views

* Grid view.
* List view.
* Filmstrip.
* Fullscreen preview.
* Compare view.
* Multi-image comparison.
* Metadata view.

Search and filtering
Support:

* Filename.
* Capture date.
* Import date.
* Camera model.
* Lens.
* ISO.
* Aperture.
* Shutter speed.
* Focal length.
* Rating.
* Color label.
* File format.
* Resolution.
* Keywords.
* GPS metadata where present.

Implement asynchronous indexing and thumbnail generation.
Support catalogs containing hundreds of thousands of photographs without loading all records into the interface.
Use virtualization and pagination.
Detect offline storage devices and missing media.
Allow users to relink moved files and folders.
16. Import and photo ingest
Implement:

* File importing.
* Folder importing.
* Recursive folder importing.
* Camera memory card importing.
* Copy.
* Move.
* Reference-in-place importing.
* Duplicate detection.
* Metadata presets.
* Naming templates.
* Date-based folder organization.
* Optional backup copies.
* Preview generation.
* Import-time presets.

For destructive file operations, show clear confirmation and recovery information.
Never delete or modify source photographs unexpectedly.
Investigate tethered camera capture through supported maintained backends.
Do not claim support for camera models that have not been verified.
17. Presets and batch editing
Implement a comprehensive preset system.
Support:

* Development presets.
* Color grading presets.
* Camera profiles.
* Export presets.
* Brush presets.
* Mask presets.
* Effect presets.
* Custom presets.
* Preset folders.
* Favorites.
* Import and export of presets.
* Selective preset application.

Provide instant preset previews.
Implement batch operations:

* Synchronize selected adjustments.
* Copy and paste development settings.
* Auto white balance where available.
* Batch exposure correction.
* Batch resizing.
* Batch renaming.
* Batch metadata modification.
* Batch watermarking.
* Batch conversion.
* Batch export.

Preserve individual image adjustments when users apply selected parameter groups.
All batch operations must provide progress, cancellation, and meaningful error reporting.
18. GPU acceleration
GPU acceleration is mandatory for suitable workloads.
Use WGPU and WGSL for:

* Layer compositing.
* Blend modes.
* Canvas rendering.
* Image transformations.
* Resampling.
* Color adjustments.
* Tone curves.
* LUT processing.
* Blur.
* Sharpening.
* Masks.
* Brush rendering.
* Gradients.
* Histogram computation.
* Image filters.
* Preview generation.
* High-resolution image processing.

Investigate Slint and WGPU texture interoperability.
Use compatible versions and avoid unnecessary GPU readbacks.
Implement:

* GPU texture pools.
* Tiled textures.
* Dirty-region rendering.
* GPU compute pipelines.
* Shader caching.
* Asynchronous texture uploads.
* VRAM-aware caching.
* Multi-resolution image pyramids.
* Reduced-copy processing.
* Device capability detection.
* Safe device-loss handling.
* CPU fallback where feasible.

Support:

* NVIDIA GPUs.
* AMD GPUs.
* Intel GPUs.
* Apple Silicon.
* Integrated graphics.

Target supported Vulkan, Direct3D, and Metal backends.
Include GPU selection on multi-GPU systems where supported.
Do not display hardware acceleration as active unless actual GPU processing has been verified.
19. Image processing and filters
Build a non-destructive filter system.
Include:

* Gaussian blur.
* Motion blur.
* Radial blur.
* Box blur.
* Surface blur.
* Lens blur.
* Sharpen.
* Unsharp mask.
* High-pass filtering.
* Median filtering.
* Bilateral filtering.
* Noise reduction.
* Bloom.
* Glow.
* Vignette.
* Film grain.
* Chromatic aberration.
* Lens distortion.
* Pixelation.
* Mosaic.
* Posterization.
* Threshold.
* Invert.
* Black and white.
* Sepia.
* Edge detection.
* Emboss.
* Oil painting effects.
* Halftone.
* Gradient maps.
* Displacement.
* Color lookup.
* Perspective correction.

Every effect should expose typed, validated parameters.
Allow effects to be reordered, disabled, duplicated, masked, and reset.
Create procedural effects where practical.
Implement high-quality preview and final-render modes.
20. Typography and vector graphics
Implement:

* Editable text layers.
* Font browsing.
* Font size and weight.
* Kerning.
* Tracking.
* Leading.
* Paragraph alignment.
* Text wrapping.
* Vertical text where supported.
* Text on paths.
* Text outlines.
* Text shadows.
* Gradients.
* Shape fills.
* Shape strokes.
* Bezier paths.
* Vector masks.
* SVG importing.
* Basic SVG exporting.
* Vector transformations.

Use a proper text shaping system that supports Unicode and complex scripts.
Investigate compatible shaping libraries and platform font discovery.
Preserve text editability until explicitly rasterized.
Do not automatically rasterize vector or text layers during ordinary editing.
21. Layer styles
Implement non-destructive layer styles, including:

* Drop shadow.
* Inner shadow.
* Outer glow.
* Inner glow.
* Stroke.
* Bevel and emboss.
* Color overlay.
* Gradient overlay.
* Pattern overlay.

Allow multiple style instances where appropriate.
Provide style presets and adjustable parameters.
GPU-accelerate supported effects.
22. Professional color management
Color accuracy is a core product requirement.
Implement:

* ICC profile support.
* Embedded profile detection.
* Working color spaces.
* Display color management.
* Profile assignment.
* Profile conversion.
* Soft proofing.
* Rendering intents.
* Gamut warnings.
* Monitor profiles where accessible.
* Linear-light processing.
* High-bit-depth image processing.

Support relevant color spaces:

* sRGB.
* Adobe RGB.
* Display P3.
* ProPhoto RGB.
* Rec.2020.
* XYZ.
* Lab.
* Linear RGB.
* ACES-compatible workflows where implemented.
* CMYK workflows where supported by the selected backend.

Use Little CMS, OpenColorIO, or other appropriate maintained integrations.
Implement scopes and analysis tools:

* RGB histogram.
* Luminance histogram.
* Individual channel histograms.
* Highlight clipping warnings.
* Shadow clipping warnings.
* Color sampler.
* Color picker.
* Gamut visualization.

Preserve profiles during export when requested.
Do not simply rename color spaces without transforming pixel values correctly.
23. Channels and advanced compositing
Implement:

* Red, green, and blue channels.
* Alpha channels.
* Channel visualization.
* Channel-based selections.
* Channel mixing.
* Channel-based masks.
* Channel copying.
* Channel calculations.
* Luminosity masks.
* Color-based decomposition.

Support high-precision compositing.
Investigate professional CMYK channel workflows with reliable color-managed backends.
24. Local AI Studio
Create an optional, local-first AI workspace.
Core photo editing functionality must not require AI models.
Use maintained local inference backends and appropriately licensed models.
AI-assisted features

* Subject segmentation.
* Background removal.
* Sky segmentation.
* Object selection.
* Semantic masks.
* Object removal.
* Image inpainting.
* Image outpainting.
* Image upscaling.
* Denoising.
* Deblurring.
* Face restoration.
* Old photo restoration.
* Automatic masking.
* Automatic photo categorization.
* Semantic photo search.
* Duplicate and near-duplicate detection.

Investigate suitable model families for:

* Segmentation.
* Super-resolution.
* Restoration.
* Inpainting.
* Image embeddings.

AI model manager
Implement:

* Optional model downloads.
* Model size information.
* Licensing information.
* Checksum verification.
* Configurable model storage.
* Custom model importing where supported.
* CPU and GPU provider selection.
* VRAM requirements.
* Download cancellation.
* Model removal.
* Offline inference.

Support NVIDIA CUDA, DirectML, CPU inference, and other supported execution providers as appropriate.
Do not require mandatory cloud APIs or user accounts.
Never download multiple gigabytes of AI models without explicit user consent.
Label generated or synthesized image content appropriately within the editing workflow.
Do not execute untrusted model-provided code.
25. Advanced photography processing
Implement or investigate the following computational photography workflows:
HDR merging

* Exposure-bracketed image alignment.
* HDR merging.
* Deghosting.
* Tone mapping.
* High-dynamic-range output.

Panorama stitching

* Feature matching.
* Image alignment.
* Projection selection.
* Seam blending.
* Exposure matching.
* Automatic cropping.

Focus stacking

* Image alignment.
* Sharpness estimation.
* Focus mask generation.
* Blending.
* Manual refinement.

Additional workflows

* Exposure blending.
* Multi-image noise reduction.
* Astrophotography stacking.
* Image alignment.
* Perspective correction.
* High-resolution image stitching.

Provide preview controls and retain original images.
Clearly communicate the limitations of automatic results.
26. Image format support
Implement a dynamic format capability registry.
Support available codecs for:

* JPEG.
* PNG.
* WebP.
* AVIF.
* JPEG XL.
* TIFF.
* BMP.
* GIF.
* ICO.
* HEIF.
* HEIC.
* OpenEXR.
* Radiance HDR.
* TGA.
* DDS.
* SVG.
* Camera RAW formats.
* Other supported formats.

Support animated image formats where appropriate.
Investigate layered document interoperability with:

* OpenRaster.
* PSD.
* PSB.
* Other documented exchange formats.

Implement PSD import/export to the extent supported by reliable libraries and documented format specifications.
Do not claim perfect Photoshop compatibility.
When importing unsupported effects or layer types, display an accurate compatibility report.
Never silently discard important document content.
Preserve metadata, transparency, bit depth, and color profiles whenever the destination format supports them.
27. Universal built-in file converter
Create a standalone File Converter workspace that does not require opening an editing document or photo catalog.
Support conversions through extensible format-specific backends.
Prioritize:
Images

* PNG.
* JPEG.
* WebP.
* AVIF.
* JPEG XL.
* TIFF.
* BMP.
* HEIC.
* ICO.
* GIF.
* EXR.
* HDR.
* SVG rasterization.
* Supported RAW formats.

Additional optional categories

* Video.
* Audio.
* Documents.
* Archives.

Use FFmpeg for supported audiovisual conversion.
Use suitable specialized backends for document and archive conversion.
Do not treat FFmpeg as a universal converter for unrelated file types.
Only expose conversion paths that have actually been implemented.
Converter features

* Batch conversion.
* Folder conversion.
* Recursive processing.
* Resize.
* Crop.
* Rotation.
* Compression.
* Color-space conversion.
* Format conversion.
* Metadata preservation.
* Metadata removal.
* EXIF removal.
* Color profile embedding.
* Alpha handling.
* Bit-depth conversion.
* Animated image conversion.
* Watermarking.
* Output naming templates.
* Output folder selection.
* Quality controls.
* Lossless output where supported.
* Conversion queues.
* Progress reporting.
* Cancellation.
* Retry.
* Conversion history.

Never overwrite source files by default.
Protect against malicious files, decompression bombs, archive path traversal, and unsafe subprocess arguments.
28. Professional export
Implement a complete export workspace.
Support:

* Single-image export.
* Batch export.
* Layer export.
* Selected-region export.
* Artboard export.
* Transparent images.
* High-bit-depth output.
* Color-managed export.
* Web optimization.
* Print-ready export where supported.
* Custom output dimensions.
* DPI/PPI metadata.
* Compression controls.
* Quality settings.
* Metadata configuration.
* Watermarks.
* Filename templates.
* Export presets.
* Background processing.

Provide estimated output sizes when reasonably calculable.
Include original presets for:

* Web images.
* High-quality JPEG.
* Lossless archival.
* Transparent graphics.
* Social media.
* Wallpapers.
* Print.
* Thumbnails.
* Professional intermediate formats.

Validate format capabilities before exporting.
Warn when converting a document to a format that cannot preserve transparency, layers, HDR, or high bit depth.
29. Native project format
Design a documented, versioned project format.
Store:

* Canvas information.
* Layer hierarchy.
* Masks.
* Selection data.
* Blend modes.
* Effects.
* Text.
* Vector paths.
* Color profiles.
* RAW development settings.
* Linked assets.
* Embedded assets.
* Document metadata.
* History information where configured.

Use suitable compression and chunked storage.
Support:

* Atomic saves.
* Autosave.
* Crash recovery.
* Backup history.
* Project migration.
* Portable project packaging.
* Save as.
* Project duplication.
* Asset relinking.

Avoid rewriting entire enormous documents unnecessarily where incremental persistence is practical.
Investigate checksums and corruption detection.
Support XMP sidecar import/export where compatible.
Keep catalog information independent from individual editing documents.
30. Undo, redo, and history
Create an efficient, comprehensive editing history system.
Support:

* Undo.
* Redo.
* History panel.
* Named snapshots.
* Development snapshots.
* Revert to saved state.
* Branching history where practical.
* Configurable history memory limits.
* Disk-backed history for expensive image operations.

Avoid duplicating complete image buffers for every brush stroke.
Use tiled differences, command logs, checkpoints, or other efficient techniques.
Ensure undo and redo function correctly for both RAW development and advanced image editing.
31. Performance requirements
Performance is a primary architectural constraint.
Target:

* Responsive 60 Hz and high-refresh-rate interactions.
* Smooth zooming and panning.
* Low-latency brush strokes.
* Responsive adjustment sliders.
* Efficient processing of high-megapixel RAW files.
* Efficient editing of large layered documents.
* Smooth photo library navigation.
* Background rendering without freezing the interface.
* Large photo catalogs.
* Predictable RAM and VRAM usage.

Implement:

* Tile-based image processing.
* Dirty-region updates.
* Incremental rendering.
* Image pyramids.
* Lazy decoding.
* Thumbnail caches.
* Preview caches.
* LRU eviction.
* Bounded worker queues.
* Cancellation of obsolete processing tasks.
* Parallel processing.
* GPU texture reuse.
* Memory budgeting.
* Disk-backed scratch storage.
* Adaptive preview quality.

Provide configurable cache and scratch disk locations.
Create diagnostics displaying actual:

* CPU usage.
* GPU usage where measurable.
* RAM usage.
* VRAM usage where measurable.
* Render latency.
* Brush latency.
* Cache usage.
* Active processing backend.
* GPU capabilities.

Never fabricate benchmark results.
Benchmark against documented workloads, resolutions, layer counts, GPU models, and hardware configurations.
32. Plugin and scripting architecture
Design extensible versioned interfaces for:

* Custom image filters.
* WGSL shaders.
* Brushes.
* Effects.
* RAW processing backends.
* Image format handlers.
* Converter backends.
* AI models.
* Export presets.
* Automation commands.
* Themes.

Investigate WebAssembly-based extensions or isolated external plugin processes.
Provide optional Python scripting for advanced automation and image-processing workflows.
Python must not be required for normal application operation.
Support:

* Batch automation.
* Custom processing scripts.
* Document manipulation.
* Photo catalog queries.
* Export automation.

Provide documented APIs and working examples.
Do not automatically execute untrusted scripts or plugins.
Avoid unstable Rust dynamic-library ABI dependencies.
33. Settings and customization
Implement searchable settings for:

* Themes.
* Accent colors.
* Keyboard shortcuts.
* Workspace layouts.
* Toolbar customization.
* GPU selection.
* GPU acceleration.
* RAM usage limits.
* VRAM usage limits.
* Cache locations.
* Scratch disks.
* Autosave.
* History limits.
* RAW defaults.
* Color management.
* Monitor profiles.
* AI model directories.
* Plugin management.
* Export defaults.
* Privacy.
* Logging.

Allow exporting and importing application settings.
Keep the application local-first.
Do not introduce mandatory accounts, telemetry, subscriptions, advertisements, or cloud dependencies.
34. Platform support and packaging
Target Windows, Linux, and macOS.
Prioritize Windows and Linux.
Windows

* x86-64.
* ARM64 where supported.
* Portable ZIP.
* Installer.
* Start Menu integration.
* File associations.
* Uninstaller.
* Optional custom Rust-based installer.

Linux

* AppImage.
* DEB.
* RPM.
* Arch package.
* Flatpak where feasible.
* Native tarball.
* Wayland support.
* X11 support.
* Desktop integration.
* Proper XDG directory handling.

macOS

* Apple Silicon.
* Intel where practical.
* Application bundle.
* DMG.
* Code signing and notarization documentation.

Verify all dependency and codec redistribution rights.
Provide third-party notices and a software bill of materials.
35. Testing
Create meaningful automated tests for every major subsystem.
Unit tests
Test:

* Blend mode mathematics.
* Alpha compositing.
* Color conversions.
* Layer operations.
* Masks.
* Selections.
* Brush interpolation.
* Image transformations.
* Curve interpolation.
* RAW adjustment evaluation.
* Project serialization.
* Catalog queries.
* Preset application.
* Metadata handling.
* Format capability validation.

Integration tests
Test:

* Image importing.
* RAW importing with lawful test fixtures.
* GPU image processing.
* CPU fallback.
* Layer compositing.
* Mask rendering.
* Brush painting.
* Photo catalog indexing.
* Batch processing.
* Image exporting.
* Project saving and reopening.
* Catalog recovery.
* Converter functionality.
* Optional AI inference.

Visual regression testing
Create reference-image tests for:

* Blend modes.
* Color adjustments.
* Tone curves.
* Filters.
* Masks.
* Text rendering.
* Brush strokes.
* Scaling.
* Compositing.

Use justified numerical tolerances for platform-dependent GPU results.
End-to-end testing
Verify that a user can:

1. Launch the application.
2. Create a photo catalog.
3. Import JPEG and RAW photographs.
4. Rate and organize photographs.
5. Apply non-destructive RAW adjustments.
6. Apply local adjustment masks.
7. Open a photograph in Image Studio.
8. Add raster and adjustment layers.
9. Paint using a brush.
10. Create a selection.
11. Apply a mask.
12. Retouch an image.
13. Add editable text.
14. Apply GPU-accelerated effects.
15. Save the editable project.
16. Close and reopen the project.
17. Export a color-managed image.
18. Batch-edit multiple photographs.
19. Convert images independently of a project.
20. Recover from an interrupted operation.

Do not report tests as passing unless they have actually been executed successfully.
36. Development phases
Phase 1 — Foundation

* Repository inspection.
* Cargo workspace.
* Slint application shell.
* Theme infrastructure.
* GPU integration.
* Document model.
* Logging.
* CI.

Phase 2 — Functional image editor

* Image importing.
* Canvas rendering.
* Layers.
* Transformations.
* Selections.
* Brushes.
* Masks.
* Basic adjustments.
* Undo and redo.
* Save and export.

Phase 3 — Photography workflow

* RAW decoding.
* RAW processing pipeline.
* Develop workspace.
* Non-destructive adjustments.
* Photo catalog.
* Metadata.
* Presets.
* Batch editing.

Phase 4 — Professional editing

* Advanced brushes.
* Retouching.
* Layer styles.
* Vector layers.
* Typography.
* Color management.
* Advanced selections.
* Advanced filters.

Phase 5 — GPU optimization

* Tiled processing.
* GPU compute shaders.
* Dirty-region updates.
* Caching.
* VRAM management.
* Performance profiling.

Phase 6 — Advanced photography

* Lens correction.
* HDR merging.
* Panorama stitching.
* Focus stacking.
* Advanced masking.
* Enhanced RAW processing.

Phase 7 — AI Studio

* Local inference.
* Model manager.
* Segmentation.
* Background removal.
* Restoration.
* Upscaling.
* Inpainting.
* Semantic photo search.

Phase 8 — Converter and extensibility

* Universal converter.
* Batch queues.
* Additional codecs.
* Plugins.
* Automation.
* Python scripting.

Phase 9 — Production readiness

* Automated testing.
* Security review.
* Memory profiling.
* Performance benchmarks.
* Accessibility.
* Cross-platform validation.
* Packaging.
* Documentation.
* Release preparation.

Maintain a functional build between development phases.
If execution limits prevent completing all phases, leave the repository in a working state with precise documentation of remaining tasks.
37. Continuous integration
Create GitHub Actions workflows covering:

* Rust formatting.
* Clippy.
* Compilation.
* Unit tests.
* Integration tests.
* Visual regression tests.
* Dependency auditing.
* License checks.
* Windows builds.
* Linux builds.
* macOS builds.
* Packaging.
* Release artifacts.

Use appropriate commands:

```
cargo fmt --all -- --check
cargo clippy --workspace --all-targets
cargo test --workspace
cargo build --workspace --release
```

Distinguish unavailable hardware, skipped tests, failed tests, and successfully executed tests.
38. Documentation
Create and maintain:

* README.md
* ARCHITECTURE.md
* BUILDING.md
* CONTRIBUTING.md
* SECURITY.md
* CHANGELOG.md
* ROADMAP.md
* DEVELOPMENT_STATUS.md
* COLOR_MANAGEMENT.md
* RAW_SUPPORT.md
* FORMAT_SUPPORT.md
* GPU_SUPPORT.md
* AI_MODELS.md
* PLUGIN_DEVELOPMENT.md
* PROJECT_FORMAT.md
* THIRD_PARTY_NOTICES.md

Document installation, build dependencies, architecture, limitations, supported cameras, supported formats, and processing backends.
Keep DEVELOPMENT_STATUS.md synchronized with actual functionality.
Use explicit implementation statuses:

* Implemented and tested.
* Implemented but untested on target hardware.
* Partially implemented.
* Not implemented.
* Blocked.

39. Strict engineering rules

* Do not generate fake functionality.
* Do not create buttons that silently do nothing.
* Do not fabricate GPU acceleration.
* Do not fabricate AI functionality.
* Do not fabricate benchmark results.
* Do not block the UI with expensive processing.
* Do not destructively modify original photographs.
* Do not silently downgrade image bit depth.
* Do not mishandle color profiles.
* Do not silently discard unsupported document content.
* Do not automatically execute untrusted code.
* Do not introduce mandatory online services.
* Do not clone proprietary software interfaces.
* Do not place all application logic into a single massive file.
* Do not claim format compatibility without evidence.
* Do not prioritize visual polish over functional correctness.
* Do not stop development after implementing the UI.

Hide or disable unavailable features with meaningful explanations.
Prefer a functional and tested implementation over hundreds of incomplete features.
40. Reference documentation
Consult official documentation before implementing integrations.

* Rust: https://doc.rust-lang.org/
* Slint: https://docs.slint.dev/
* WGPU: https://wgpu.rs/
* LibRaw: https://www.libraw.org/
* OpenColorIO: https://opencolorio.org/
* Little CMS: https://www.littlecms.com/
* Lensfun: https://lensfun.github.io/
* libvips: https://www.libvips.org/
* ONNX Runtime: https://onnxruntime.ai/

Verify the APIs and capabilities of the actual selected dependency versions.
41. Final instruction
Begin by inspecting the repository, development environment, compiler versions, operating system, available dependencies, and GPU capabilities.
Create a detailed implementation plan and save it within the repository.
Immediately begin implementation.
Work autonomously within the established product scope.
Continuously build, run, test, diagnose, fix, and verify your work.
Make justified architectural decisions without unnecessarily interrupting development.
Treat the application as a serious long-term professional software product.
The final goal is a powerful native creative suite combining professional raster image editing, digital painting, non-destructive RAW photography development, photo organization, GPU-accelerated image processing, optional local artificial intelligence, and comprehensive file conversion.
Start development now.
