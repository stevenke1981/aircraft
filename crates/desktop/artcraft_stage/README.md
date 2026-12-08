# ArtCraft Stage documents

`artcraft_stage` is the shared Rust document library for Stage. It validates scene data, applies editing commands, and reads saved ArtCraft web scenes. Callers own the file dialogs, file writes, asset resolution, and UI.

## Document and editing API

- `StageDocument::from_json` and `to_json` read and write the native document. Constructors and deserialization validate stable IDs, parent links, transform values, and the render camera reference. `point_to_world` applies local transforms through the parent chain.
- Give each new node and camera a stable ID. `SceneEditor::execute` applies a `SceneCommand` and records a reversible edit. Replace a node to edit properties or change its parent. Reparenting retains the local transform. Remove or reparent children explicitly before deleting a parent.
- Call `begin_transform`, `preview_transform`, and `commit_transform` for a drag. Preview updates live in `StageSession`. Committing an effective change records one undo step. Cancelling or committing an unchanged preview leaves the document and history intact. Selection, viewport camera, and tool also live in `StageSession`.

## Coordinates and versions

Stage uses a right-handed coordinate system with +Y up. Cameras face local −Z. Positions use the same scene units as Three.js, scale is unitless, and lens focal length is in millimetres. A node stores an intrinsic **XYZ** Euler rotation in radians, as used when PageScene recreates a saved object with `new THREE.Euler(x, y, z)`. For a column vector, a local transform applies `T · Rx · Ry · Rz · S`. A child's world transform applies its local transform and then its ancestors, nearest first. [Web scene reader](../../../frontend/libs/components/pagescene/src/lib/proxy/storyteller_proxy_scene.ts)

The native envelope uses integer `version: 1`. The original web version stays with the imported source. The web editor writes `version: 2` for a fresh scene, and older saves may omit metadata such as `user_data` or use an empty timeline string. [SaveManager](../../../frontend/libs/components/pagescene/src/lib/engine/save_manager.ts) · [Web editor defaults](../../../frontend/libs/components/pagescene/src/lib/engine/editor.ts)

## Render camera

A document camera uses its position and intrinsic XYZ rotation to look along local −Z. Create and assign a camera in one undo step with `SceneCommand::CreateRenderCamera`. Apply later optics or pose edits with `SceneCommand::SetCamera`. The orbit viewport camera lives in the editing session.

The render projection uses a fixed 24 mm vertical sensor, matching the Web Stage camera controller. Vertical field of view is `2 × atan(24 / (2 × focal_length_mm))`. Horizontal field of view is `2 × atan(tan(vertical_fov / 2) × width / height)`. The preview fits the output aspect within the viewport, centered, and the frustum uses the same field of view. [Camera controller](../../../frontend/libs/components/pagescene/src/lib/engine/editor/CameraController.ts) · [Capture test scene](examples/PHASE7_FIXTURE.md)

Older files without output dimensions use 1440 × 900. Cameras without a focal length use 35 mm. Capture accepts positive dimensions up to 4,096 pixels per edge and 9,437,184 pixels total, including 4096 × 2304. Native projects can store custom output dimensions. Imported web projects preserve their original aspect metadata in the web source.

## Web scene compatibility

`web::read_web_scene` projects flat object roots, ArtCraft asset references, material values, and supported render-camera records. SaveManager uses the first camera other than `main` for rendering. Viewport camera data and the web's `selectedCameraId` stay in the original source for round trips. Skybox, timeline, and other metadata are retained as JSON. Unsupported scene entries appear as `NodeKind::Placeholder`. `camera_placeholders` exposes opaque camera records. Both provide an explanation and the original entry. [Web object format](../../../frontend/libs/components/pagescene/src/lib/proxy/storyteller_proxy_3d_object.ts) · [Camera controller](../../../frontend/libs/components/pagescene/src/lib/engine/editor/CameraController.ts)

`web::write_web_scene` starts from the retained source and applies supported edits in place. It preserves object and camera order, untouched fields, and opaque source records. Hierarchy, object and camera list edits, and transforms controlled by animation require the native format in this milestone. A clip can also bind animation tracks by object name, so the writer guards names on clip targets. If a change would lose information or the document has no imported source, the writer returns `WebSceneError::WouldLoseData` with the affected entries and reasons. A host receives a string only after successful validation.

Run `cargo test --locked -p artcraft_stage` from the workspace root. The [fixture manifest](tests/fixtures/README.md) records how the test scenes were generated from the repository's SaveManager format.
