# Task for Codex: build `artcraft-acme` (ArtCraft GUI on AcmeUI-Native)

Repo: `F:\aircraft\artcraft-src` (fork of stevenke1981/artcraft), branch `feat/acmeui-native`.
Goal: ArtCraft entirely in Rust, with the GUI on **AcmeUI-Native** (`F:\AcmeUI-Native`, wgpu, declarative widget tree) instead of egui / Tauri / TypeScript.

## Your scope (only edit files under `artcraft-acme/`)
Claude (another agent) is extracting the UI-agnostic code from `artcraft-native/` into
`crates/desktop/artcraft_core/` at the same time. **Do not edit `artcraft-native/`,
`crates/desktop/artcraft_core/` or the root `Cargo.toml`** — ask (write a note in
`artcraft-acme/NOTES_FOR_CLAUDE.md`) if you need something there.

## Reference material
- Behaviour/look to reproduce: `artcraft-native/` (egui). Read its README.md, `src/theme.rs`,
  `src/shell.rs`, `src/ui/*`, `src/pages/*`, `src/prompt_box/*`, `src/feed/grid.rs`, `src/overlays/*`.
- Framework: `F:\AcmeUI-Native` — read `AGENTS.md`, `docs/guides/SDK_GUIDE.md`,
  `docs/architecture/API_DESIGN.md`, `docs/architecture/DESIGN_SYSTEM.md`, and `apps/playground`
  as an example app.
- Depend on AcmeUI via git: `https://github.com/stevenke1981/AcmeUI-Native`, rev `9f5254a`
  (crates acme-ui, acme-core, acme-platform, acme-render-wgpu, acme-theme, acme-widgets, acme-text,
  acme-layout as needed). Its toolchain is 1.88+, edition 2024; local rustc is 1.99.

## Phase 1 (do now, no backend needed)
1. App window + custom title bar, sidebar (Home, Create Image, Create Video, Create Audio,
   Library, other tools), content panel header — matching `artcraft-native/src/shell.rs`.
2. Theme tokens matching `artcraft-native/src/theme.rs` (near-black surfaces, white/15 hairlines,
   3 px control radius, brand blue, Archivo/Inter/Geist Mono from `artcraft-native/assets/fonts`).
3. Reusable widgets/icons equivalent to `artcraft-native/src/ui/*` (buttons, toasts, icons).
4. Page skeletons: Create Image / Video / Audio with a prompt box UI (editor, model selector,
   aspect/resolution/count pickers, generate button) driven by a **trait-based view-model** that
   uses mock data for now (`src/mock.rs`), so it can be swapped for `artcraft_core` later.
5. `ARTCRAFT_SCREENSHOT=<png>` + `ARTCRAFT_PAGE=<page>` + `ARTCRAFT_SCREENSHOT_EXIT=1` diagnostics
   like artcraft-native, if AcmeUI supports offscreen/frame capture (acme-render-cpu may help).

## Rules
- Follow the repo's `AGENTS.md` (+ `.claude/rules/code-style.md`): two-space indent, `log` macros
  (never println!), no panics in non-test code, no `#[allow]` to silence lints, colours/sizes/fonts
  only from theme tokens, keyboard-navigable controls with accessible names (AcmeUI AccessKit),
  tests assert relations not chosen constants. Placeholder features must say so in the UI.
- The AcmeUI git dependency is a deliberate departure from rule 10 (storytold-only git deps): note it
  in `artcraft-acme/README.md`.
- `cargo build -p artcraft_acme` and `cargo test -p artcraft_acme` must pass; `cargo clippy -p artcraft_acme`
  clean. Run them yourself and paste real results.
- Commit to branch `feat/acmeui-native` with small commits (only your files). Do not push.
- When Phase 1 is done, write a summary in `artcraft-acme/NOTES_FOR_CLAUDE.md` (what is done,
  how to run, what API from artcraft_core you need) and stop.

---

# Phase 2: wire artcraft-acme to artcraft_core (real backend)

`artcraft_core` is committed (`fd4e878`). Read `crates/desktop/artcraft_core/README.md`.
Build in the real workspace now (no scratch copy): set `LIBCLANG_PATH=C:/Program Files/LLVM/bin`
and `SQLX_OFFLINE=true`. Delete `artcraft-acme/scratch/` when done (it is 4.3 GB).

Scope: `artcraft-acme/` only (plus `Cargo.lock`). If artcraft_core needs a change, write it in
`NOTES_FOR_CLAUDE.md` instead of editing it.

1. `Repaint` impl over a winit `EventLoopProxy`; UI thread calls `Backend::drain` each frame.
2. Sign-in: reuse existing session (core's session import), device-code "Sign in with browser" and
   username/password; show user + credits in the title bar. Signed-out state must stay usable.
3. Real model catalog (`Backend::load_models`, `Event::Models`) replacing mock choices; keep the
   mock only behind `ARTCRAFT_MOCK=1` for screenshots/tests.
4. Live cost on Generate (`estimate_cost`), `generate` + `EnqueueMeta`, job polling into
   `feed::FeedStore`; feed grid with pending/failed/finished cards and thumbnails through
   `MediaCache<T>` (upload RGBA into AcmeUI textures).
5. Library page with paging; lightbox (prev/next, copy prompt, download, delete).
6. Errors and unsupported features are shown as such (rule 15). Tests assert behaviour.

Same rules as Phase 1 (build/test/clippy pass, small commits, do not push). Update
`NOTES_FOR_CLAUDE.md` with results and stop.

---

# Phase 3: port the remaining tools (replace every "SOON" entry)

Phase 2 verified by Claude (15/42/28 tests pass, live catalog loads). Reference implementations:
pages in `frontend/apps/artcraft/app/src/pages/Page*`, shared UI in `frontend/libs/components/*`,
backend in `crates/desktop/artcraft/src/**/commands/*` (Tauri commands, already Rust) and the API
clients in `crates/api_clients/*`. Clean-room rule 23 does not block this: it is our own repo.

**Scope change:** you may now edit `crates/desktop/artcraft_core/` too, but additively — new
backend calls / events / tests, and the Phase 2 follow-ups (typed failure events for
poll_jobs/load_batch/load_prompt; media token / path on delete/download errors). Do not change
`artcraft-native/` behaviour; it must still build and pass `cargo test -p artcraft_native`.
Port Tauri command logic into core (no tauri types), keeping the same API endpoints/payloads.

Work in this order, committing after each step, and keep every step green:

**3a. Server-job tools** (upload → job → result in feed/library):
Remove Background (`PageRemoveBackground`, `enqueue_image_bg_removal_command`, fal/BYO provider
choice like Create Image), Image Watermark Remover, Background Change, Image Angles (`PageAngles`),
Image → 3D Object (`generate_mesh_command`; show result card + open/download the GLB),
Image → 3D World (`generate_splat_command` / worldlabs; result card + open in browser/download),
Video Watermark Remover. Cost estimate on the button where the Tauri app has one.

**3b. Local media tools:** Frame Extractor (`PageVideoFrameExtractor`; use FFmpeg on PATH like
artcraft-native's video.rs, fail clearly when missing) and Video Editor (`PageVideoEditor`: trim /
timeline as far as the TS version goes).

**3c. Canvas tools:** Draw (`PageDraw`) and Edit Image canvas (konva in `libs/components/pagedraw`):
layers, brush/eraser, mask painting, inpaint (`enqueue_image_inpaint_command`), prompted edit
(`enqueue_edit_image_command`). Implement the canvas as an AcmeUI custom-drawn widget + CPU
raster (`image` crate); undo/redo.

**3d. 3D Stage (`PageScene`, ~13k lines Three.js in `libs/components/pagescene`)**: do NOT port yet.
Write `artcraft-acme/docs/3D_STAGE_PLAN.md`: what the engine does (scene graph, gizmos, character
posing, camera, kitbash assets, render-to-image), and a proposed Rust/wgpu design + milestone list.
Leave the sidebar entry as SOON with a link to the web app.

Same rules as before (AGENTS.md, theme tokens, keyboard + AccessKit, unsupported = shown as such,
tests assert behaviour, build/test/clippy `--no-deps` green for artcraft_acme, artcraft_core,
artcraft_native, small commits, do not push). Use `target/` (ignored) for QA artefacts, not a
workspace copy. After each sub-step append results to `NOTES_FOR_CLAUDE.md`. Stop after 3d.

---

# Phase 4 / 3D Stage milestone 1: Document and compatibility

Phase 3 verified by Claude (tests 32/50/28 pass, clippy clean, 8 tool pages render, core changes
additive). Now implement **milestone 1** of `artcraft-acme/docs/3D_STAGE_PLAN.md` only:

- `StageDocument`: versioned, serializable; stable IDs, parent links, local transforms, visibility,
  locks, material settings, asset references, render camera. Session state (selection, viewport
  camera, tool, drag preview) kept separate.
- Scene commands with undo/redo: one undo entry per transform gesture; reject cycles and
  non-finite transforms at the document boundary.
- Compatibility reader (and writer where lossless) for the web app's `SaveManager` format
  (`frontend/libs/components/pagescene/src/lib/engine/save_manager.ts`): `scene`, `cameras`,
  `selectedCameraId`, `skybox`, `timeline`. Unsupported entries load as placeholders that keep
  their source data; saving that would drop data is refused with a report naming the entries.
- Establish and document coordinate system, rotation order/units and version conventions
  (match Three.js semantics of the source).
- Fixtures: build saved-scene fixtures that cover primitives, assets, cameras and timeline from
  the TS types/serializer (our own repo; record provenance next to the fixtures). Round-trip
  tests: stable IDs and transform equivalence after save/reload (assert relations/tolerances).
- Code placement: put the document model in a new UI-free crate `crates/desktop/artcraft_stage`
  (add it to root `Cargo.toml` members — allowed for this step) so both GUIs and future
  automation can use it. No viewport/rendering in this milestone; the sidebar entry stays SOON.

Same rules as before (AGENTS.md, no panics in non-test code, no lint `allow`, tests assert
behaviour, build/test/clippy `--no-deps` green for artcraft_stage, artcraft_acme, artcraft_core,
artcraft_native; small commits; do not push; QA artefacts in ignored `target/`). Append results
to `NOTES_FOR_CLAUDE.md` and stop after milestone 1.

---

# Phase 5 / 3D Stage milestone 2: Viewport and editing

Milestone 1 verified by Claude (stage 8+14 tests, acme 32, core 50, native 28 pass; clippy
`--no-deps` adds nothing; scope clean). Now implement **milestone 2** of
`artcraft-acme/docs/3D_STAGE_PLAN.md` only:

- Replace the 3D Stage "SOON" page in `artcraft-acme` with a native editor over
  `artcraft_stage::StageDocument` (keep the "Open in web app" link available).
- Viewport: render a small primitive scene (box, sphere, plane, cylinder at least) with a lit
  mesh pass + depth buffer into a wgpu texture, plus grid and selection outline/gizmo passes.
  Reuse AcmeUI's wgpu device/version; if AcmeUI cannot present an external texture, use the
  bounded async readback fallback described in the plan and record its measured cost in NOTES.
- Camera navigation (orbit / pan / zoom, frame selected) as session state, not document state.
- Selection by pointer (CPU ray vs. mesh bounds or an ID pass) and from an Outliner panel that
  shares the same selection. Pointer rays must account for the viewport rect, DPI scale and
  projection.
- Translate / rotate / scale gizmo with CPU handle picking, world/local space and snapping; each
  drag is exactly one undo entry through `artcraft_stage` commands. Numeric inspector fields and
  keyboard shortcuts use the same commands.
- Add primitive, delete, lock, hide, undo, redo — all reachable by keyboard and pointer, with
  AccessKit roles/names on the Outliner, inspector and viewport surface; locked objects cannot
  be transformed; hidden objects are not pickable.
- Switching sidebar pages and back must keep the scene, active camera and undo history.
- Put any rendering-independent math (rays, picking, gizmo hit tests, camera orbit) in a
  testable module (in `artcraft_stage` if it is UI-free, else in `artcraft-acme`) and test it:
  handle picking at 100% and 150% DPI, the 960x640 minimum window, hidden/locked exclusions,
  one undo per gesture. Assert relations/tolerances, not chosen constants.
- QA: produce screenshots via `ARTCRAFT_PAGE` / `ARTCRAFT_SCREENSHOT` (into ignored `target/`) of
  the stage at 960x640 and a larger size with a selected object and gizmo visible, inspect them
  yourself, and dump the AccessKit tree for the stage page. Report anything you could not verify.
- You may edit `artcraft-acme/` and `crates/desktop/artcraft_stage/`. Do not edit
  `artcraft-native/`, `artcraft_core` or root `Cargo.toml` (note needs in NOTES_FOR_CLAUDE.md).
  New dependencies must have licences on the repo's allowlist (MIT/Apache-2.0 etc.); prefer
  `glam` if a math crate is needed.

Same rules as before (AGENTS.md, no panics in non-test code, no lint `allow`, theme tokens,
build/test/clippy `--no-deps` green for artcraft_stage, artcraft_acme, artcraft_core,
artcraft_native; small commits; do not push). Append results to `NOTES_FOR_CLAUDE.md` and stop
after milestone 2.

---

# Phase 6 / 3D Stage milestone 3: Kitbash and local project

Milestone 2 verified by Claude (stage 27, acme 33, core 50, native 28 pass; clippy `--no-deps`
adds nothing; scope clean; screenshots at 1440x900 and 960x640@150% inspected). Small
follow-ups to fold in: the "Rotate" toolbar label renders like "Rctate" at 1440x900 (check
glyph/kerning or label width), and the shortcut hint text is small at the minimum window.

Now implement **milestone 3** of `artcraft-acme/docs/3D_STAGE_PLAN.md` only:

- Import a local GLB (file picker + drag-and-drop onto the viewport) and resolve an ArtCraft
  Library 3D model through the **same** asset cache. Decode GLB meshes, PBR base colour /
  metallic-roughness / normal textures off the UI thread; keep decoded data and GPU handles in
  an evictable, size-bounded cache; the document stores only media tokens / local paths.
- Bound file size, triangle count, texture dimensions and decoder work; reject over-limit or
  malformed files with a clear message (add them to a hostile-input test sweep).
- Drag placement: drop onto the ground / hit surface under the pointer (ray from M2 math),
  correct scale (respect glTF units, metres) and orientation (+Y up).
- Results are attached to the requesting scene + node: a download that finishes after the
  scene was replaced or the node deleted must not populate anything (test this).
- Missing files, unsupported formats and load failures show in the Outliner as placeholders
  with the reason and a Retry action (keyboard + AccessKit reachable).
- Local project: save / open a native Stage project file (via `artcraft_stage`), reopen
  restores geometry references, materials, transforms and IDs; tests assert equivalence.
- Library models: use the existing `artcraft_core` media/Library APIs. If core needs a new API
  (e.g. listing 3D models or downloading GLB bytes), do **not** edit core: write the exact
  signature you need in `NOTES_FOR_CLAUDE.md`, implement against a trait with a mock, and mark
  the real Library route as NOT_RUN. Never present the mock as working Library access.
- Fixtures: generate GLB fixtures procedurally in Rust (our own work, provenance recorded); no
  downloaded third-party models. Include the plan's perf fixture: 20 visible GLB instances,
  up to 250k triangles total, eight 1K textures. Measure on this machine (RTX 3060) at
  1440x900, 100% scaling, a 10 s orbit: presented frame time p95 (target <= 33.3 ms), load
  time, memory; record device/backend/DPI. Measure capture-free readback cost separately and
  confirm input stays responsive while loading.
- New dependencies (e.g. `gltf`) must be MIT/Apache-2.0 or otherwise on the repo's licence
  allowlist; record why each is needed.
- QA: screenshots (into ignored `target/`) of an imported textured GLB, a placeholder with
  error + Retry, and the perf scene; inspect them yourself and dump the AccessKit tree.

Same rules as before: edit only `artcraft-acme/` and `crates/desktop/artcraft_stage/`; AGENTS.md
rules (no panics in non-test code, no lint `allow`, theme tokens, tests assert relations);
build/test/clippy `--no-deps` green for artcraft_stage, artcraft_acme, artcraft_core,
artcraft_native; small commits; do not push. Append results to `NOTES_FOR_CLAUDE.md` and stop
after milestone 3.

---

# Phase 7 / 3D Stage milestone 4: Render camera and PNG

Milestone 3 verified by Claude (stage 37, acme 39 pass; clippy `--no-deps` clean for stage and
acme; M3 commits touch only `artcraft-acme/`, `crates/desktop/artcraft_stage/` and the root
`Cargo.lock`). Claude will implement the requested core `load_library_glb` API separately;
keep the Library route NOT_RUN until then.

Now implement **milestone 4** of `artcraft-acme/docs/3D_STAGE_PLAN.md` only:

- Render camera in the document (separate from the viewport camera): position/orientation,
  focal length (mm, with sensor/FOV mapping documented), output aspect and target pixel size.
  Show the render-camera frustum in the viewport, a "view through render camera" mode with
  letterbox framing guides, and numeric Inspector controls (keyboard + AccessKit reachable).
  Camera edits go through the same undo commands; save/reopen restores them (round-trip test).
- Still capture: freeze a document snapshot, render the render camera to an offscreen target
  at exactly the requested width x height (test several sizes incl. odd and non-256-aligned
  widths; handle row padding). Draw output passes only: no grid, outlines, gizmos, frustum,
  or selection. Encode PNG off the UI thread; save locally via a native save dialog with
  atomic write. Capture must leave viewport camera, selection, document and undo history
  untouched (test this).
- Bound output size (document the max) and GPU memory; reject invalid sizes with a clear
  message. Errors (device lost, readback failure, write failure, cancel) show an actionable
  message with Retry and leave the editor usable; add tests for each recoverable path.
- QA scene with clearly different viewport and render cameras. Verify framing against the
  frustum, exact pixel dimensions, and absence of overlays by pixel-level assertions (not only
  eyeballing). Screenshots and exported PNGs into ignored `target/phase7-qa/`; inspect them
  yourself, get an independent visual + accessibility review, dump the AccessKit tree.
- Measure capture readback + PNG encode time at 1440x900 and at the max size, and confirm the
  UI stays responsive during capture (RTX 3060, record backend/DPI as in M3). Fold in the M3
  note: PNG encode currently runs on the window thread; move it off.
- Library upload: use the existing `artcraft_core` upload APIs if they fit. If core needs a
  new API, do **not** edit core: write the exact signature in `NOTES_FOR_CLAUDE.md`,
  implement against a trait with a mock, and mark the real upload NOT_RUN. Never present the
  mock as working upload; local save must work without sign-in.

Same rules as before: edit only `artcraft-acme/` and `crates/desktop/artcraft_stage/`; AGENTS.md
rules (no panics in non-test code, no lint `allow`, theme tokens, tests assert relations);
build/test/clippy `--no-deps` green for artcraft_stage, artcraft_acme, artcraft_core,
artcraft_native; small commits; do not push. Append results to `NOTES_FOR_CLAUDE.md` and stop
after milestone 4.
