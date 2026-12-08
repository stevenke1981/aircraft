# ArtCraft on AcmeUI-Native

This Rust desktop app uses AcmeUI-Native for its interface and `artcraft_core` for the ArtCraft service. Each image, video, and audio page keeps its own draft, loads the available models and settings, and displays pending, failed, and finished generations. The Generate button shows the current credit estimate when ArtCraft supplies one.

## Run

Run this command from the ArtCraft workspace root.

```powershell
$env:LIBCLANG_PATH = 'C:/Program Files/LLVM/bin'
$env:SQLX_OFFLINE = 'true'
cargo run -p artcraft_acme
```

The app uses the existing native or desktop sign-in when available. Choose **Sign in** to approve a code in your browser or enter your username or email and password. Browser approval can continue when its dialog closes. While signed out, you can still edit drafts and browse available models. Drafts last until the app closes.

**Library** pages through the files on your account. Open a thumbnail to see the file, read or copy its prompt, choose where to download the original, or confirm deletion. Video uses still thumbnails and the preview dialog labels unavailable playback. The composer identifies models that require an uploaded reference.

**Tools** lists server tools and Draw. Draw and **Edit Image** share a local canvas. The **Frame Extract** and **Edit Video** pages use `ffmpeg` and `ffprobe` on `PATH`.

Tab and Shift+Tab move between controls. Enter or Space activates a control. Inside a picker, use the arrow keys to move, Enter to choose, and Escape to close and return to the trigger. In the prompt, Enter inserts a line break and Ctrl+Enter generates (Command+Enter on macOS). In the media preview, Left and Right navigate previously loaded files, and Escape closes the dialog.

## 3D Stage

Select a primitive in the viewport or Outliner, then edit its position, rotation in degrees, or scale in the Inspector. Enter or Tab commits a field. Escape discards the field edit or cancels a gizmo drag. The Scene, viewport camera and undo history stay open while you visit other pages. The **Open in web app** link opens the ArtCraft web editor. [Native 3D Stage plan](docs/3D_STAGE_PLAN.md)

| Action                | Pointer                         | Keyboard with viewport focus                         |
| --------------------- | ------------------------------- | ---------------------------------------------------- |
| Orbit, pan, zoom      | Right drag, middle drag, wheel   | Arrow keys, Shift+arrow keys, +/−                     |
| Frame selection       | Frame                          | F                                                    |
| Select a tool         | Select, Move, Rotate, Scale     | Q, W, E, R                                           |
| Transform or nudge    | Drag a colored handle           | X/Y/Z chooses an axis, [ or ] nudges                  |
| Hide, lock, delete    | Inspector buttons               | H, L, Delete                                         |
| Undo and redo         | Undo and Redo                   | Ctrl+Z and Ctrl+Shift+Z (Command on macOS)             |

Use Tab and Enter for primitive creation, World/Local axes, snapping, and the rest of the toolbar. Use Up and Down on an Outliner row to select adjacent objects. World-axis scaling of rotated objects uses weighted local scale factors, because scene transforms store position, rotation, and scale.

Choose **Import GLB** to add a local model at the scene origin, or drop a GLB onto the viewport to place its authored origin at the surface under the pointer. Models use glTF metres and the +Y up axis. The Outliner shows why a model could not load. Restore the GLB if it moved, then focus **Retry** and press Enter.

Use **Save project** and **Open project** for local `.stage.json` files (Ctrl+S and Ctrl+O, or Command on macOS). Projects store node IDs, transforms, materials, and file references. Keep the referenced GLBs at those paths when reopening a project. ArtCraft Library model downloads are unavailable in this build.

**Render camera** opens its Inspector. Use **Add render camera** in older projects without one. Edit position in metres, rotation in degrees, focal length in millimetres, and output width and height in pixels. The document stores these values and the output aspect follows the pixel ratio. **View through camera** fits that frame inside the viewport and preserves your orbit view.

**Save PNG** writes the committed scene from the render camera using the chosen dimensions. The PNG contains scene lighting and materials. Editing guides appear in the viewport. Each output edge may be up to 4096 pixels and the total may be up to 9,437,184 pixels, including 4096 × 2304. **Cancel capture** stops an in-progress save before the file is committed. **Retry capture** opens the save dialog using the current scene. Local PNG saving is available without signing in. Library PNG upload is currently unavailable.

## PNG diagnostics

```powershell
$env:ARTCRAFT_MOCK = '1'
$env:ARTCRAFT_PAGE = 'library'
$env:ARTCRAFT_SCREENSHOT = Join-Path (Get-Location) 'artcraft-acme\library.png'
$env:ARTCRAFT_SCREENSHOT_EXIT = '1'
cargo run -p artcraft_acme
Remove-Item Env:ARTCRAFT_MOCK, Env:ARTCRAFT_PAGE, Env:ARTCRAFT_SCREENSHOT, Env:ARTCRAFT_SCREENSHOT_EXIT
```

`ARTCRAFT_MOCK=1` uses an offline catalog and sample media. With mock mode and `ARTCRAFT_SCREENSHOT_EXIT=1`, the CPU renderer writes a 1440×900 RGB PNG and exits. Set `ARTCRAFT_SCREENSHOT_SIZE=960x640` and, optionally, `ARTCRAFT_SCREENSHOT_SCALE=1.5` to set the logical size and pixel scale of that capture. Stage captures include the GPU-rendered viewport. Set `ARTCRAFT_ACCESSKIT_DUMP` to a JSON output path to capture the same scene's accessibility tree with logical bounds and focus.

In windowed mode, `ARTCRAFT_SCREENSHOT` saves the scene at the window's actual size and DPI. Set `ARTCRAFT_SCREENSHOT_EXIT=1` to close the window after capture. Stage diagnostics wait for the viewport frame. Other pages can show loading states on their first frame. An invalid page or an unwritable output path produces a nonzero exit.

`ARTCRAFT_PAGE` accepts `home`, `create-image`, `create-video`, `create-audio`, and `library`. The short aliases are `image`, `video`, and `audio`. Tool previews use `tools`, `draw`, `edit-image`, `stage`, `video-editor`, `frame-extractor`, `remove-background`, `background-change`, `image-angles`, `create-object`, `create-world`, `image-watermark-remover`, and `video-watermark-remover`.

For Stage diagnostics, set `ARTCRAFT_STAGE_PROJECT` to a local project path. Generate the original Stage sample projects from the workspace root with `cargo run -p artcraft_stage --example phase6_fixture -- artcraft-acme/target/phase6-qa/fixtures`. In Stage mock mode, set `ARTCRAFT_STAGE_WINDOW=1` and omit the screenshot paths to exercise a native window at `ARTCRAFT_SCREENSHOT_SIZE` and `ARTCRAFT_SCREENSHOT_SCALE`. Set `RUST_LOG=artcraft_acme=debug` for presentation intervals and Stage worker timings.

Set `ARTCRAFT_STAGE_CAMERA_VIEW=1` in Stage mock mode to start with the render camera preview and its Inspector open. The [camera fixture](../crates/desktop/artcraft_stage/examples/PHASE7_FIXTURE.md) shows different compositions in orbit and render camera views.

## Code

| File                | Responsibility                                                    |
| ------------------- | ----------------------------------------------------------------- |
| `src/window.rs`     | winit repaint proxy, wgpu presentation, and AccessKit adapter     |
| `src/workspace.rs`  | Core requests, event handling, feed stores, and texture uploads   |
| `src/catalog.rs`    | Model choices, option validation, and OmniGen request fields      |
| `src/shell.rs`      | Account title bar, navigation, and page header                    |
| `src/prompt_box.rs` | Shared composer and media-specific pickers                        |
| `src/gallery.rs`    | Paged feeds and media cards                                       |
| `src/overlay.rs`    | Sign-in, account, media preview, and delete confirmation          |
| `src/mock.rs`       | Offline catalog, simulation, and sample artwork                   |
| `src/render.rs`     | AcmeUI scene, hit regions, and AccessKit semantics                |
| `src/stage.rs`      | Stage editing session, scene commands, camera, and viewport work  |
| `src/theme.rs`      | ArtCraft colors, sizing, and bundled font references              |

The AcmeUI git dependency at `9f5254a` is the deliberate exception to Craft rule 10 for this crate. The host connects AcmeUI's AccessKit tree to winit because this revision's platform runner supplies no adapter hookup. Cosmic Text, which AcmeUI also uses, registers the workspace's Archivo, Inter, and Geist Mono bytes for app typography and multiline editing.

See the asset sources and license notices in [NOTICE](NOTICE) and the verification and handoff for each phase in [NOTES_FOR_CLAUDE.md](NOTES_FOR_CLAUDE.md).
