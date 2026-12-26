ADDITIONAL DEVELOPMENT REQUIREMENT — PROFESSIONAL VECTOR GRAPHICS AND ILLUSTRATION STUDIO
1. Mission
Extend the existing Rust + Slint photo editing application with a comprehensive professional vector graphics, illustration, typography, and SVG editing workspace.
The goal is to integrate the functionality associated with Adobe Illustrator, Inkscape, and professional vector design software into the existing photo editing application.
Do not create a separate executable.
Do not rewrite the existing photo editor, RAW development workspace, or digital painting workspace.
Reuse the existing GPU renderer, document model, layer system, color management, project format, export system, resource manager, and undo/redo infrastructure.
Create an original professional user interface rather than copying proprietary software interfaces.
Vector graphics must remain editable vector objects throughout the workflow.
Do not implement vector editing as a superficial raster drawing system.
2. Vector Studio workspace
Create a dedicated Vector Studio workspace.
Include:

* GPU-accelerated vector canvas.
* Professional vector editing toolbar.
* Layers panel.
* Object hierarchy.
* Properties inspector.
* Appearance panel.
* Swatches panel.
* Gradient editor.
* Stroke editor.
* Symbols browser.
* Artboard manager.
* Typography panel.
* Alignment panel.
* Boolean operations panel.
* Pathfinder-style shape operations.
* SVG source editor.
* Asset browser.
* Export panel.

Maintain the existing AMOLED black and purple design language.
Support customizable workspace layouts, dockable panels, keyboard shortcuts, fullscreen canvas editing, and high-DPI displays.
3. Authoritative vector document model
Implement a proper retained vector document model.
Support:

* Stable object identifiers.
* Object hierarchies.
* Groups.
* Nested groups.
* Paths.
* Parametric shapes.
* Text objects.
* Embedded images.
* Linked images.
* Symbols.
* Clipping paths.
* Masks.
* Gradients.
* Patterns.
* Strokes.
* Fills.
* Effects.
* Transform matrices.
* Object metadata.
* Multiple artboards.

Use sufficiently precise document coordinates.
Maintain document geometry independently from viewport resolution.
Use consistent affine transformations and coordinate-space conversions.
Avoid accumulating unnecessary transformation errors.
Store editable source geometry separately from generated rendering geometry.
Preserve parametric shapes until users explicitly convert them into editable paths.
4. Professional vector canvas
Extend the existing canvas to support:

* Infinite or configurable workspace bounds.
* Smooth zooming.
* Cursor-centered zooming.
* Canvas panning.
* Canvas rotation.
* Multiple artboards.
* Outline view.
* Pixel preview.
* Overprint preview where correctly implemented.
* Wireframe view.
* Transparency preview.
* Presentation mode.
* Isolation mode.
* Rulers.
* Guides.
* Grids.
* Reference images.

Provide fast rendering of complex documents containing thousands of vector objects.
Implement spatial indexing for object selection and viewport culling.
Support accurate object hit testing.
Distinguish between selecting a fill, selecting a stroke, and selecting a bounding box.
Ensure very small shapes and thin strokes remain selectable at appropriate zoom levels.
5. Professional vector editing tools
Create a compact vertical toolbar with original icons and familiar vector editing conventions.
Include:
Selection tools

* Object selection.
* Direct anchor-point selection.
* Group selection.
* Lasso selection.
* Magic-wand-style appearance selection.
* Select same fill.
* Select same stroke.
* Select same appearance.
* Select same object type.

Path tools

* Pen tool.
* Pencil tool.
* Curvature tool.
* Add anchor point.
* Delete anchor point.
* Convert anchor point.
* Join paths.
* Cut paths.
* Scissors tool.
* Knife tool.
* Smooth tool.
* Path simplification.
* Freehand vector drawing.

Shape tools

* Rectangle.
* Rounded rectangle.
* Ellipse.
* Circle.
* Polygon.
* Star.
* Line.
* Arc.
* Spiral.
* Grid.
* Custom parametric shapes.

Transformation tools

* Move.
* Rotate.
* Scale.
* Reflect.
* Shear.
* Free transform.
* Perspective transform where applicable.
* Envelope deformation.
* Mesh deformation.

Appearance tools

* Fill.
* Stroke.
* Gradient.
* Mesh gradient.
* Eyedropper.
* Width tool.
* Blend tool.
* Pattern tool.
* Shape builder.

Typography tools

* Point text.
* Area text.
* Text on path.
* Vertical text where supported.
* Text editing.

Every enabled tool must be genuinely functional.
Provide tool-specific contextual controls and keyboard shortcuts.
6. Bezier path engine
Implement a robust vector geometry engine.
Support:

* Line segments.
* Quadratic Bezier curves.
* Cubic Bezier curves.
* Elliptical arcs.
* Open paths.
* Closed paths.
* Multiple subpaths.
* Compound paths.
* Winding rules.
* Even-odd fill rules.

Implement:

* Anchor point editing.
* Independent control handles.
* Mirrored control handles.
* Smooth anchor points.
* Corner anchor points.
* Automatic smooth points.
* Handle length adjustment.
* Path reversal.
* Path splitting.
* Path joining.
* Path subdivision.
* Curve extrema calculation.
* Curve flattening with configurable tolerances.
* Path simplification.
* Path smoothing.
* Accurate bounds.
* Path length measurement.
* Point sampling along paths.
* Closest-point calculations.

Use robust numerical methods and appropriately maintained geometry libraries.
Investigate Rust libraries such as kurbo, lyon, and suitable path operation backends.
Verify actual capabilities and licensing before selecting dependencies.
Avoid naive geometry implementations that fail on self-intersections, near-coincident segments, or complex paths.
7. Boolean geometry operations
Implement professional shape operations:

* Union.
* Intersection.
* Difference.
* Exclusion.
* Divide.
* Trim.
* Merge.
* Crop.
* Outline.
* Compound path creation.
* Compound path release.

Support complex curved paths, multiple contours, and holes.
Preserve geometry as accurately as practical.
Avoid unnecessarily converting smooth curves into thousands of line segments.
If an operation requires approximation, document the tolerance and preserve the original source objects where possible.
Provide non-destructive live boolean groups.
Allow users to change source geometry and automatically regenerate the combined result.
Implement shape-builder interactions for combining and subtracting selected overlapping regions.
8. Parametric shapes and live geometry
Create editable parametric shape objects.
Support:

* Rectangle dimensions.
* Independent corner radii.
* Rounded corners.
* Ellipse dimensions.
* Arc start and end angles.
* Polygon side counts.
* Star point counts.
* Inner and outer radii.
* Spiral parameters.
* Grid dimensions.
* Shape rotation.
* Shape orientation.

Provide non-destructive adjustments to shape geometry.
Implement live corner editing:

* Rounded corners.
* Chamfered corners.
* Inverted corners.
* Independent per-corner values.
* Relative and absolute corner measurements.

Allow shapes to convert into ordinary editable paths.
Keep parametric metadata where appropriate.
9. Advanced stroke engine
Implement professional stroke rendering.
Support:

* Stroke width.
* Stroke color.
* Stroke opacity.
* Inside stroke alignment where geometrically meaningful.
* Center stroke alignment.
* Outside stroke alignment where geometrically meaningful.
* Butt caps.
* Round caps.
* Square caps.
* Miter joins.
* Round joins.
* Bevel joins.
* Miter limits.
* Dashed strokes.
* Custom dash patterns.
* Dash offset.
* Arrowheads.
* Custom line markers.
* Variable-width strokes.
* Width profiles.
* Tapered strokes.
* Calligraphic strokes.
* Pattern strokes.

Implement an interactive width-editing tool.
Allow stroke expansion into editable filled paths.
Maintain visually correct stroke behavior during transformations.
Provide options for scaling strokes with object transformations.
Test complex joins, very thin outlines, and high curvature.
10. Fills, gradients and patterns
Implement:

* Solid fills.
* Linear gradients.
* Radial gradients.
* Conic gradients where supported internally.
* Elliptical gradients.
* Multiple gradient stops.
* Gradient midpoint controls.
* Gradient opacity.
* Gradient transformations.
* Gradient repetition.
* Gradient reflection.
* Image fills.
* Pattern fills.
* Procedural fills.
* Gradient meshes.
* Freeform gradient-style interpolation where implemented.

Create a visual gradient editor.
Allow direct manipulation of:

* Gradient position.
* Angle.
* Radius.
* Stops.
* Colors.
* Opacity.
* Spread behavior.

Implement reusable pattern resources.
Provide seamless pattern creation with live repeating previews.
Support editable pattern transforms, spacing, scale, and rotation.
Clearly warn when advanced gradients or patterns cannot be represented faithfully in an exported SVG.
11. Appearance and non-destructive effects
Create a professional object appearance system.
Allow a single vector object to contain:

* Multiple fills.
* Multiple strokes.
* Independent opacity settings.
* Blend modes.
* Clipping relationships.
* Editable effects.

Support non-destructive effects including:

* Drop shadow.
* Inner shadow.
* Glow.
* Blur.
* Roughen.
* Offset path.
* Transform.
* Repeat.
* Distort.
* Zigzag.
* Twist.
* Corner rounding.
* Displacement where practical.
* Raster effects with configurable resolution.

Allow users to reorder, disable, duplicate, and remove appearance effects.
Implement an expand-appearance operation that converts supported live appearances into editable geometry.
When an effect cannot be represented as vector geometry, explain whether rasterization is required.
Never silently rasterize an entire vector document.
12. Alignment, distribution and snapping
Implement comprehensive layout controls.
Support:

* Align left.
* Align right.
* Align top.
* Align bottom.
* Align horizontal center.
* Align vertical center.
* Distribute horizontally.
* Distribute vertically.
* Equal spacing.
* Distribution by centers.
* Distribution by edges.
* Align to selection.
* Align to artboard.
* Align to key object.

Implement smart guides and snapping to:

* Object edges.
* Bounding boxes.
* Anchor points.
* Path intersections.
* Object centers.
* Artboard edges.
* Grid intersections.
* Guides.
* Equal spacing.
* Rotation increments.

Show contextual snapping indicators.
Support configurable snapping sensitivity.
Avoid snapping conflicts by establishing clear priorities.
Allow temporary snapping overrides through keyboard modifiers.
13. Precision transformations and measurements
Provide a comprehensive transform panel.
Support:

* Exact X and Y coordinates.
* Exact width and height.
* Aspect ratio locking.
* Exact rotation.
* Scale percentages.
* Shear.
* Reflection.
* Transformation origin selection.
* Transformation repetition.
* Duplicate-and-transform.
* Relative transformations.
* Absolute transformations.
* Reset transformations.

Support document units including:

* Pixels.
* Millimeters.
* Centimeters.
* Inches.
* Points.
* Picas.
* User-configurable units where appropriate.

Implement consistent unit conversion.
Do not confuse physical document dimensions with raster export resolution.
Provide measurement tools for:

* Distances.
* Angles.
* Path lengths.
* Object dimensions.
* Bounding boxes.
* Areas where mathematically appropriate.

Allow numeric inputs to accept simple arithmetic expressions.
14. Artboards and multiple-page documents
Implement professional artboard management.
Support:

* Multiple artboards.
* Independent artboard dimensions.
* Artboard naming.
* Artboard duplication.
* Artboard rearrangement.
* Artboard orientation.
* Artboard presets.
* Artboard background.
* Bleed settings.
* Safe-area guides.
* Exporting selected artboards.
* Batch artboard export.

Ship presets for:

* Icons.
* Logos.
* Social media graphics.
* Wallpapers.
* Business cards.
* Posters.
* Flyers.
* Certificates.
* Web graphics.
* Print documents.

Allow objects to exist outside artboard boundaries.
Define clearly how overlapping artboards affect preview and export.
15. Professional typography
Extend the existing text engine.
Support:

* Point text.
* Area text.
* Text on paths.
* Font browsing.
* Font search.
* Font previews.
* Font size.
* Font weight.
* Font style.
* Font stretching.
* Variable fonts.
* Kerning.
* Tracking.
* Leading.
* Baseline shift.
* Superscript.
* Subscript.
* Paragraph spacing.
* Alignment.
* Justification.
* Indentation.
* Columns.
* Text wrapping.
* Text overflow detection.
* Character styles.
* Paragraph styles.
* OpenType features where supported.

Implement Unicode-aware text shaping.
Support:

* Complex scripts.
* Bidirectional text.
* Right-to-left languages.
* Ligatures.
* Combining characters.
* Font fallback.
* Unicode text segmentation.

Investigate appropriate native text shaping libraries.
Maintain editable text.
Implement text-to-outlines conversion only when explicitly requested.
Warn about missing fonts and substituted fonts.
Do not bundle copyrighted fonts without redistribution rights.
16. Symbols and reusable components
Create a reusable asset system for vector documents.
Support:

* Symbols.
* Linked symbol instances.
* Independent instances.
* Nested symbols.
* Symbol editing.
* Symbol variants.
* Symbol libraries.
* Reusable object groups.
* Reusable appearance styles.
* Global styles.
* Shared color swatches.

Changes to a symbol should propagate to linked instances.
Allow individual instance overrides where appropriate.
Provide asset management tools for importing, exporting, organizing, tagging, and searching symbols.
17. Professional color and swatches
Integrate the existing color management infrastructure.
Create a swatches system supporting:

* Global swatches.
* Local swatches.
* Color groups.
* Custom palettes.
* Gradient swatches.
* Pattern swatches.
* Color themes.
* Named colors.
* Spot color definitions where correctly supported.

Support color representations including:

* RGB.
* HSL.
* HSV.
* Lab.
* CMYK where color-managed workflows are supported.
* Hexadecimal color values.

Support ICC profiles and the existing application's working color spaces.
Provide accessible contrast checking for graphics intended for user interfaces and websites.
Allow modifying a global swatch to update all objects referencing it.
Do not pretend that RGB colors are equivalent to accurately converted CMYK colors.
18. Vector brushes and illustration
Integrate professional vector illustration tools with the existing painting workspace.
Support:

* Pressure-sensitive vector brushes.
* Calligraphic vector brushes.
* Artistic vector brushes.
* Pattern brushes.
* Scatter-style vector brushes.
* Variable-width brush strokes.
* Freehand path drawing.
* Stroke smoothing.
* Simplification.
* Vector erasing where geometrically appropriate.

Support stylus pressure and tilt through the existing tablet input infrastructure where available.
Preserve editable vector strokes.
Allow converting brush strokes into ordinary vector geometry.
Integrate with raster painting so artists can freely combine vector and raster layers in the same document.
19. Image tracing and raster-to-vector conversion
Implement a real image tracing subsystem.
Allow users to convert raster images into editable vector paths.
Support:

* Black-and-white tracing.
* Grayscale tracing.
* Color tracing.
* Logo tracing.
* Line-art tracing.
* Silhouette tracing.
* Multi-color tracing.

Expose controls for:

* Threshold.
* Color count.
* Noise filtering.
* Path precision.
* Corner sensitivity.
* Curve smoothing.
* Minimum region size.
* Simplification.
* Background removal.

Investigate suitable maintained tracing libraries and algorithms.
Generate real editable vector paths.
Avoid embedding the original raster image and falsely labeling it as a vector conversion.
Provide side-by-side previews and tracing statistics.
Allow users to refine the resulting paths manually.
20. Professional SVG editing
SVG support is a core requirement.
Implement robust SVG importing, editing, rendering, and exporting.
Support commonly used SVG elements and features:

* Paths.
* Rectangles.
* Circles.
* Ellipses.
* Lines.
* Polygons.
* Polylines.
* Groups.
* Transforms.
* Fills.
* Strokes.
* Gradients.
* Patterns.
* Clip paths.
* Masks.
* Embedded images.
* Text where supported.
* Symbols.
* Use references.
* ViewBox.
* PreserveAspectRatio.
* Styles.
* Supported filters.

Preserve document dimensions, coordinate systems, transformations, and visual appearance.
Investigate usvg, resvg, and suitable maintained SVG parser and renderer libraries.
Do not rely exclusively on a rendering library if it discards authoring information required for editable SVG round-tripping.
Maintain an editable SVG representation or appropriate source-preservation mechanism.
Preserve supported attributes and metadata where feasible.
Provide a compatibility report for unsupported SVG features.
21. SVG source code editor
Create an integrated SVG source editor.
Support:

* XML syntax highlighting.
* Line numbers.
* Search and replace.
* Formatting.
* Validation.
* Error reporting.
* Live preview.
* Attribute editing.
* Element navigation.
* Object-to-source mapping where practical.
* Source-to-object selection.
* Undo and redo.

Allow users to switch between visual design and source editing.
Changes to valid SVG source should update the visual document.
Changes made visually should update the serialized SVG representation.
Preserve unsupported source information where safely possible.
Invalid source edits must not destroy the last valid document state.
Treat imported SVG as untrusted data.
Disable script execution, event handlers, unsafe external references, and unintended network access.
Do not allow XML external entity expansion or other unsafe XML processing behavior.
22. SVG optimization and developer tools
Create a dedicated SVG optimization interface.
Support:

* Removing unnecessary metadata.
* Removing unused definitions.
* Removing redundant groups.
* Simplifying transformations.
* Optimizing path commands.
* Configurable numeric precision.
* Duplicate definition removal.
* Optional ID minification.
* Optional style minification.
* Removing invisible objects when safe.
* Configurable whitespace removal.

Never silently perform destructive optimizations.
Provide before-and-after file size comparisons.
Provide visual comparison to detect rendering changes.
Allow users to copy:

* Raw SVG source.
* SVG snippets.
* SVG path data.
* CSS-compatible data URIs.
* Base64-encoded SVG.
* Selected object SVG.
* Supported framework component representations as optional exporters.

Include export presets optimized for:

* Websites.
* Application icons.
* Slint assets.
* Icon libraries.
* Favicons.
* Logos.
* High-quality illustrations.

23. Icon and logo design tools
Create workflows specifically for professional icon and logo development.
Include:

* Pixel grids.
* Icon alignment guides.
* Optical alignment guides.
* Safe zones.
* Symmetry guides.
* Geometric construction.
* Grid-based drawing.
* Consistent stroke controls.
* Exact coordinate editing.
* Multi-size previews.
* Monochrome preview.
* Dark background preview.
* Light background preview.

Support pixel-aligned designs without forcing every vector document onto integer coordinates.
Provide batch icon export at multiple sizes.
Create original design templates.
Do not copy existing proprietary logos or icon collections.
24. Advanced vector construction
Implement:

* Object blending.
* Intermediate shape generation.
* Shape morphing.
* Offset paths.
* Inset paths.
* Path outlining.
* Path simplification.
* Pattern repetition.
* Radial repetition.
* Grid repetition.
* Symmetrical duplication.
* Mirror repetition.
* Along-path duplication.
* Envelope distortion.
* Perspective grids.
* Isometric design tools.

Support adjustable procedural parameters where practical.
Keep generated objects linked to their source definitions until expanded.
25. Mesh gradients and deformation
Implement progressively:

* Editable gradient meshes.
* Mesh control points.
* Mesh handles.
* Per-point colors.
* Color interpolation.
* Envelope deformation.
* Bicubic mesh deformation.
* Object warping.
* Text warping.
* Perspective deformation.

Preserve non-destructive source objects.
Provide configurable mesh resolution.
Clearly distinguish native editable functionality from export representations.
When exporting unsupported mesh features, offer explicit rasterization or supported vector approximation options.
26. Data-driven graphics and charts
Add tools for creating editable vector data visualizations.
Support:

* Bar charts.
* Line charts.
* Pie charts.
* Donut charts.
* Scatter plots.
* Basic diagrams.
* Flowcharts.
* Organizational charts.

Allow importing:

* CSV.
* JSON.
* Tabular text.

Expose configurable colors, labels, axes, typography, and spacing.
Ensure numeric data is represented accurately.
Allow generated graphics to remain linked to their data until converted to ordinary vector objects.
Reuse existing symbol and style resources.
27. Print and publishing support
Implement professional print preparation functionality.
Support:

* Physical document dimensions.
* Bleed guides.
* Trim guides.
* Crop marks.
* Registration marks where appropriate.
* Color profiles.
* Color-managed PDF output.
* High-resolution raster effects.
* Font embedding where permitted.
* Transparency handling.
* Soft proofing.
* Overprint settings where genuinely supported.

Investigate PDF/X-compatible output using suitable maintained backends.
Do not label an export as print-standard compliant unless it has been validated against that standard.
Provide preflight checks for:

* Missing fonts.
* Unsupported effects.
* Low-resolution embedded images.
* Invalid artboards.
* Missing linked assets.
* Color profile issues.
* Transparency compatibility.
* Bleed requirements.

28. Import and export formats
Support reliable import/export workflows for:
Vector formats

* SVG.
* Plain SVG.
* SVGZ where supported.
* PDF.
* EPS where supported and safely processed.
* OpenRaster as an interchange option for suitable raster/vector workflows.
* Other documented formats supported by reliable backends.

Investigate limited AI file interoperability for PDF-compatible content or documented supported structures.
Do not promise full Adobe Illustrator project compatibility.
Raster formats
Reuse the existing export infrastructure for:

* PNG.
* JPEG.
* WebP.
* AVIF.
* TIFF.
* BMP.
* ICO.
* JPEG XL where supported.
* Other available image formats.

Support:

* Single-object export.
* Selection export.
* Artboard export.
* Multiple-artboard export.
* Batch export.
* Transparent export.
* Density-based exports.
* Exact pixel dimensions.
* Vector-preserving exports.

Warn users when a target format cannot preserve editable objects, text, gradients, or advanced effects.
29. Batch asset exporting
Create automated export workflows for designers and developers.
Allow users to assign export settings to individual objects or artboards.
Support:

* Multiple resolutions.
* Multiple output formats.
* Filename templates.
* Export scales.
* Output folders.
* Shared presets.
* Automatic background export when explicitly enabled.

Allow exporting application icon packs and design assets from one source document.
Provide progress reporting, cancellation, and detailed errors.
Never overwrite unrelated source assets without explicit authorization.
30. Integration with the photo editor
Vector Studio must integrate seamlessly with the existing application.
Allow users to:

* Add editable vector graphics to raster documents.
* Add vector shapes above RAW photographs.
* Use vector paths as raster layer masks.
* Use vector shapes as SVG-compatible assets.
* Add raster photographs inside vector clipping paths.
* Paint above vector artwork.
* Apply non-destructive adjustments to mixed-media documents.
* Combine typography, vector graphics, photographs, and illustrations.
* Edit embedded vector documents.
* Reuse existing color profiles.
* Use existing filters where appropriate.
* Switch between Vector Studio, Image Studio, and Painting Studio without losing work.

Do not create incompatible independent document architectures.
Vector objects must remain editable when switching workspaces.
Rasterize only when explicitly requested or when necessary for a particular export operation.
31. Integration with the video editor
Design vector assets so they can be used in the related Rust + Slint video editing application.
Support:

* Optimized static SVG export.
* Transparent PNG export.
* Multi-resolution icon export.
* Editable vector asset exchange through documented shared formats.
* Motion graphics asset preparation.
* Exporting path data.
* Exporting layered vector assets where supported.
* Compatible color profile handling.

Where practical, share vector geometry and rendering crates between the applications.
Do not require the video editor to be installed.
Do not couple the two applications through undocumented internal project structures.
Use versioned, documented interchange interfaces.
32. GPU rendering and performance
Use the existing WGPU and WGSL infrastructure for vector rendering where appropriate.
Investigate compatible native vector rendering approaches, including maintained GPU path rendering and tessellation libraries.
Consider libraries such as:

* Vello.
* lyon.
* kurbo.
* tiny-skia.
* resvg.

Choose compatible implementations based on actual requirements, dependency compatibility, licensing, rendering accuracy, and performance.
Do not integrate every listed library unnecessarily.
Implement:

* GPU-accelerated path rendering.
* Anti-aliasing.
* Accurate stroke rendering.
* Gradient rendering.
* Efficient clipping.
* Mask rendering.
* Texture caching.
* Glyph caching.
* Geometry caching.
* Spatial indexing.
* Viewport culling.
* Dirty-region updates.
* Incremental rendering.
* Bounded background queues.
* GPU memory budgeting.

Avoid rebuilding the entire scene after every anchor-point movement.
Avoid tessellating unchanged paths repeatedly.
Support appropriate CPU fallbacks.
Maintain responsive interaction at high zoom levels and with complex vector documents.
Measure actual performance.
33. Project format and compatibility
Extend the existing native project format to preserve:

* Vector geometry.
* Parametric shapes.
* Editable text.
* Artboards.
* Gradients.
* Patterns.
* Appearance stacks.
* Symbol definitions.
* Symbol instances.
* Global swatches.
* Live boolean operations.
* Vector masks.
* Object transforms.
* Embedded raster assets.
* Linked assets.
* SVG metadata.
* Color profiles.

Implement versioned schema migrations.
Maintain compatibility with existing photo editing and painting projects.
Preserve undo and redo across vector operations.
Implement atomic saves, autosave, crash recovery, and resource relinking.
34. Vector plugin and automation APIs
Extend the existing plugin system.
Support:

* Custom path effects.
* Procedural shape generators.
* Custom vector brushes.
* Geometry processing.
* Export backends.
* Import backends.
* Color palette generators.
* Pattern generators.
* Custom appearance effects.
* Document automation.

Provide documented automation interfaces for creating, modifying, selecting, organizing, and exporting vector objects.
Support optional Python scripting through the existing trusted execution infrastructure.
Investigate WebAssembly-based extensions where suitable.
Do not execute imported scripts or plugins automatically.
35. Testing requirements
Add unit tests for:

* Bezier evaluation.
* Path splitting.
* Path joining.
* Path bounds.
* Curve length estimation.
* Hit testing.
* Affine transforms.
* Fill rules.
* Boolean operations.
* Stroke joins.
* Stroke caps.
* Gradient interpolation.
* Snapping.
* Unit conversions.
* Object parenting.
* Symbol references.
* Geometry serialization.
* Undo and redo.

Add integration tests for:

* Creating vector documents.
* Editing anchor points.
* Drawing shapes.
* Performing boolean operations.
* Applying gradients.
* Creating editable text.
* Importing SVG.
* Exporting SVG.
* SVG round-trip fidelity.
* Image tracing.
* Multiple artboards.
* Raster/vector layer integration.
* PDF exporting.
* Batch icon exporting.
* Project recovery.

Create visual regression fixtures for:

* Complex paths.
* Self-intersecting paths.
* Fill rules.
* Clipping.
* Transparency.
* Strokes.
* Gradients.
* Text.
* Patterns.
* Nested transforms.
* High-DPI rendering.
* SVG compatibility.

Test malformed and malicious SVG files.
Test pathological geometry cases and very large documents.
Do not claim successful SVG fidelity or format compatibility without actual testing.
36. Development phases
Phase 1:

* Audit existing application.
* Vector document model.
* Vector canvas integration.
* Basic shapes.
* Object selection.
* Transform controls.
* SVG import and export.

Phase 2:

* Bezier path editing.
* Anchor-point tools.
* Stroke engine.
* Gradients.
* Boolean operations.

Phase 3:

* Typography.
* Artboards.
* Alignment.
* Snapping.
* Swatches.
* Symbols.

Phase 4:

* Appearance effects.
* Advanced brushes.
* Patterns.
* Live shape construction.
* Image tracing.

Phase 5:

* SVG source editor.
* SVG optimization.
* Developer exports.
* Icon design tools.
* Batch asset exporting.

Phase 6:

* Advanced deformation.
* Gradient meshes.
* Data visualization.
* Print preparation.
* PDF interoperability.

Phase 7:

* GPU optimization.
* Large-document testing.
* Plugin APIs.
* Cross-application asset exchange.
* Documentation.
* Production readiness.

Maintain a working build between implementation phases.
Prioritize complete, genuinely functioning workflows.
37. Strict engineering requirements

* Do not rewrite the existing photo editor.
* Do not introduce a separate executable.
* Keep Rust as the primary implementation language.
* Keep Slint as the primary GUI.
* Reuse existing GPU infrastructure.
* Preserve existing painting and photography features.
* Do not silently rasterize vector graphics.
* Do not fake image tracing.
* Do not fake boolean geometry operations.
* Do not implement SVG editing as a static preview.
* Do not fabricate GPU acceleration.
* Do not claim perfect proprietary format compatibility.
* Do not silently discard unsupported document content.
* Do not execute untrusted SVG scripts.
* Do not copy proprietary application interfaces or assets.
* Do not introduce mandatory cloud services or subscriptions.
* Do not sacrifice geometry accuracy for superficial visual polish.
* Do not stop development after creating the interface.

Update architecture documentation, implementation status, roadmap, supported format documentation, and test coverage.
Continuously build, run, profile, test, diagnose, fix, and verify the implementation.
The final goal is a single professional native creative application combining advanced photo manipulation, RAW photography development, digital painting, professional vector illustration, SVG development, typography, logo design, and asset creation.
Begin implementation immediately.
