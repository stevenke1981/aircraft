# ArtCraft on AcmeUI-Native

This Rust desktop preview uses the ArtCraft shell and creation experience on AcmeUI-Native's widget tree, layout, and wgpu renderer. The image, video, and audio pages keep independent in-memory drafts and offer example models and output settings. Generate shows a simulation summary. Sign-in, generation history, and the desktop studio tools display their availability in the preview.

## Run

Run this command from the ArtCraft workspace root.

```powershell
cargo run -p artcraft_acme
```

Tab and Shift+Tab move between controls. Enter or Space activates a control. Inside a picker, use the arrow keys to move, Enter to choose, and Escape to close and return to its trigger. In the editor, Enter inserts a line break and Ctrl+Enter runs the simulation (Command+Enter on macOS). Drafts last until the app closes.

## PNG diagnostics

```powershell
$env:ARTCRAFT_PAGE = 'create-video'
$env:ARTCRAFT_SCREENSHOT = Join-Path (Get-Location) 'artcraft-acme\video.png'
$env:ARTCRAFT_SCREENSHOT_EXIT = '1'
cargo run -p artcraft_acme
Remove-Item Env:ARTCRAFT_PAGE, Env:ARTCRAFT_SCREENSHOT, Env:ARTCRAFT_SCREENSHOT_EXIT
```

With `ARTCRAFT_SCREENSHOT_EXIT=1`, the CPU renderer writes the app's 1440×900 scene as an RGB PNG and the process exits. With only `ARTCRAFT_SCREENSHOT`, the window opens normally and the first presented scene is also rasterized to PNG at the actual window size and DPI. An invalid page or an unwritable output path produces a nonzero exit.

`ARTCRAFT_PAGE` accepts `home`, `create-image`, `create-video`, `create-audio`, and `library`. The short aliases are `image`, `video`, and `audio`. Tool previews use `create-object`, `create-world`, `edit-image`, `stage`, `video-editor`, `remove-background`, and `frame-extractor`.

## Code

| File                   | Responsibility                                                      |
| ---------------------- | ------------------------------------------------------------------- |
| `src/window.rs`        | Native chrome, wgpu presentation, and Windows UI Automation bridge |
| `src/shell.rs`         | Declarative title bar, navigation, and page header                  |
| `src/prompt_box.rs`    | Shared editor and media-specific pickers                            |
| `src/view_model.rs`    | Draft, catalog choices, and submission contract                     |
| `src/mock.rs`          | In-memory catalog and simulated submissions                        |
| `src/render.rs`        | AcmeUI scene, hit regions, and AccessKit semantics                  |
| `src/theme.rs`         | ArtCraft colors, sizing, and bundled font references                |

The AcmeUI git dependency at `9f5254a` is the deliberate exception to Craft rule 10 for this crate. The host connects AcmeUI's AccessKit tree to winit because this revision's platform runner supplies no adapter hookup. Cosmic Text, which AcmeUI also uses, registers the workspace's Archivo, Inter, and Geist Mono bytes for app typography and multiline editing.

Asset sources and license notices are in [NOTICE](NOTICE). Phase 1 checks and the `artcraft_core` integration handoff are in [NOTES_FOR_CLAUDE.md](NOTES_FOR_CLAUDE.md).
