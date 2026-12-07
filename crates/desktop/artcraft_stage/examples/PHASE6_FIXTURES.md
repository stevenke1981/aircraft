# Stage kitbash fixtures

`phase6_fixture.rs` models an original workshop signal pylon from analytic rings and generates its color, metallic-roughness, and normal textures pixel by pixel. The generator and its output are offered under `MIT OR Apache-2.0`. It uses no external media, fonts, photographs, model files, or production Library records. Asset orientation and distances follow glTF 2.0's right-handed +Y-up convention and metres. [Generator](phase6_fixture.rs) · [glTF orientation and units](https://registry.khronos.org/glTF/specs/2.0/glTF-2.0.html#coordinate-system-and-units)

Run the generator from the repository root. The output directory is ignored by Git.

```powershell
cargo run --locked -p artcraft_stage --example phase6_fixture -- artcraft-acme/target/phase6-qa/fixtures
```

| Output                | Intended use                                                                                  |
|-----------------------|-----------------------------------------------------------------------------------------------|
| `pylon.glb`           | Standalone 1,224-triangle PBR model with six embedded 256×256 PNG textures and a ground origin. |
| `pylon.stage.json`    | Single visible pylon using a relative file reference at unit scale.                            |
| `missing.stage.json`  | One relative GLB reference to a file the generator leaves absent, for placeholder and Retry. |
| `workshop.glb`        | 11,712 triangles, four color maps, two metallic-roughness maps, and two normal maps at 1K.     |
| `workshop.stage.json` | Twenty visible objects in four staggered rows, sharing one asset and its eight textures.        |
| `manifest.json`       | Generator version, asset bounds, texture sizes, triangle counts, and measured buffer sizes.     |

The performance scene totals 234,240 rendered triangles before culling. The asset is instanced by reference so the decoded geometry and eight separately generated 1,024×1,024 textures can be shared across objects. Keep this workload and the captured manifest with timing results. The example decodes both GLBs before writing the fixtures, checks the workload range and the texture count, and requires no connection to ArtCraft. Generated files belong in the ignored QA directory.

The decoder accepts self-contained GLB 2.0 triangle-list scenes with static PBR metallic-roughness shading. It reads the default scene or the first scene when there is no default. It supports aligned interleaved and bounded sparse accessors, baked node transforms, explicit tangent frames, normal derivation for missing normals, and embedded 8-bit PNG or JPEG images. Repeating linear textures use mipmaps in the renderer. It reports unsupported features such as URI resources, non-core extensions, mesh animation, vertex colors, blending, emissive and occlusion shading, and texture options that would change the model's appearance in Stage.

Per incoming GLB the limits are 64 MiB of file data, a 4 MiB JSON chunk, 250,000 baked triangles, 750,000 source and baked vertices, and 128 levels of node hierarchy. Each texture edge is at most 4,096 pixels, with a 64 MiB total decoded RGBA budget and a 64 MiB compressed image work budget across image records. The integration sweep uses generated small meshes and textures to verify bounds and malformed-input rejection. [Integration cases](../tests/it/asset.rs)
