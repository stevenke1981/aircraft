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

**Library** pages through the files on your account. Open a thumbnail to see the file, read or copy its prompt, choose where to download the original, or confirm deletion. Video uses still thumbnails and the preview dialog labels unavailable playback. Text-only generation is supported here. The composer identifies models that require an uploaded reference, and the sidebar links available studio tools to the web app.

Tab and Shift+Tab move between controls. Enter or Space activates a control. Inside a picker, use the arrow keys to move, Enter to choose, and Escape to close and return to the trigger. In the prompt, Enter inserts a line break and Ctrl+Enter generates (Command+Enter on macOS). In the media preview, Left and Right navigate previously loaded files, and Escape closes the dialog.

## PNG diagnostics

```powershell
$env:ARTCRAFT_MOCK = '1'
$env:ARTCRAFT_PAGE = 'library'
$env:ARTCRAFT_SCREENSHOT = Join-Path (Get-Location) 'artcraft-acme\library.png'
$env:ARTCRAFT_SCREENSHOT_EXIT = '1'
cargo run -p artcraft_acme
Remove-Item Env:ARTCRAFT_MOCK, Env:ARTCRAFT_PAGE, Env:ARTCRAFT_SCREENSHOT, Env:ARTCRAFT_SCREENSHOT_EXIT
```

`ARTCRAFT_MOCK=1` uses an offline catalog and sample media. With mock mode and `ARTCRAFT_SCREENSHOT_EXIT=1`, the CPU renderer writes a 1440×900 RGB PNG and exits. With a regular window, `ARTCRAFT_SCREENSHOT` saves the first presented scene at the window's actual size and DPI. Set `ARTCRAFT_SCREENSHOT_EXIT=1` to close that window after capture. The first live scene can still show loading states. An invalid page or an unwritable output path produces a nonzero exit.

`ARTCRAFT_PAGE` accepts `home`, `create-image`, `create-video`, `create-audio`, and `library`. The short aliases are `image`, `video`, and `audio`. Tool previews use `create-object`, `create-world`, `edit-image`, `stage`, `video-editor`, `remove-background`, and `frame-extractor`.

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
| `src/theme.rs`      | ArtCraft colors, sizing, and bundled font references              |

The AcmeUI git dependency at `9f5254a` is the deliberate exception to Craft rule 10 for this crate. The host connects AcmeUI's AccessKit tree to winit because this revision's platform runner supplies no adapter hookup. Cosmic Text, which AcmeUI also uses, registers the workspace's Archivo, Inter, and Geist Mono bytes for app typography and multiline editing.

Asset sources and license notices are in [NOTICE](NOTICE). Phase 2 verification and the core integration handoff are in [NOTES_FOR_CLAUDE.md](NOTES_FOR_CLAUDE.md).
