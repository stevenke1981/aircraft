# artcraft_core

ArtCraft's desktop core with no GUI toolkit in it, shared by `artcraft-native` (egui) and
`artcraft-acme` (AcmeUI-Native).

| Module                 | What it does                                                                     |
|------------------------|----------------------------------------------------------------------------------|
| `backend`              | Tokio runtime and every API call; results come back to the UI as `Event`s        |
| `backend::media_cache` | Downloads and decodes images to RGBA; generic over the UI's texture type `T`     |
| `backend::audio`       | One clip at a time: reference previews, feed tracks, waveforms                   |
| `backend::providers`   | Midjourney and fal accounts, submitting, and the worker that finishes their jobs |
| `models`               | Model catalog from OmniGen listings, names, families and limits                  |
| `feed`                 | Feed store and types; `ModelNames` for the cards' model chip                     |
| `refs`                 | Prompt references (images, videos, audio) and keyframes                          |
| `repaint`              | `Repaint`, how background work wakes the UI                                      |

A UI wires itself in by implementing `repaint::Repaint` and, for images, passing an upload
closure to `MediaCache::poll`.

```bash
cargo test -p artcraft_core
```
