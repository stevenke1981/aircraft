# Stage dependencies and fixtures

| Component                              | Licence           | Use                                                                                            |
| -------------------------------------- | ----------------- | ---------------------------------------------------------------------------------------------- |
| `gltf`, `gltf-json`, `gltf-derive` 1.4.1 | MIT OR Apache-2.0 | GLB 2.0 schema and accessor reading. Asset I/O and image decoding use the Stage limits.          |
| `inflections` 1.1.1                    | MIT               | Transitive dependency used by the glTF schema's derive macros.                                  |
| `image` 0.25.6, `png` 0.18.1          | MIT OR Apache-2.0 | Reused workspace versions for embedded GLB image decoding and procedural PNG fixture encoding.  |
| `tempfile` 3.27.0                      | MIT OR Apache-2.0 | Reused workspace version for atomic local project writes.                                      |
| `inputkit` 0.1.0                       | MIT OR Apache-2.0 | Reads the Windows drop cursor when winit delivers a file path.                                   |
| `core-graphics` 0.25.0, `x11rb` 0.13.2 | MIT OR Apache-2.0 | Reused workspace versions for translating the macOS and X11 drop cursor into viewport coordinates. |

The original GLB fixture geometries, textures and project layouts are emitted by the Rust fixture generator. See its [provenance and regeneration instructions](../crates/desktop/artcraft_stage/examples/PHASE6_FIXTURES.md). The format reference is the [Khronos glTF 2.0 specification](https://registry.khronos.org/glTF/specs/2.0/glTF-2.0.html).
