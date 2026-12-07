# SaveManager compatibility fixtures

The generator, its synthetic inputs, and both generated JSON files are original work under `MIT OR Apache-2.0`. The generator uses only the Python standard library and builds the examples from literals in this directory. The IDs, media tokens, names, transforms, camera settings, poses, and timeline values were invented for these tests. The fixtures contain no downloaded media, production saves, credentials, or personal data.

The field structure comes from ArtCraft's own serializer and loader at commit `32ff5ae`. `save_manager_v2.json` includes flat scene roots, primitive shape keys, a GLB reference with a synthetic bone pose, texture-independent material values, distinct viewport and render cameras, a built-in skybox, and an animated timeline. Invented root and object extensions exercise preservation of opaque fields. The opaque fourth object represents an unrecognized future media kind. `save_manager_legacy.json` exercises the older timeline stub, omitted per-object and camera fields, and a primitive whose geometry comes from its object name.

- Save envelope, version, scene metadata, legacy timeline, viewport state, and cameras. [SaveManager](../../../../../frontend/libs/components/pagescene/src/lib/engine/save_manager.ts) · [Engine defaults](../../../../../frontend/libs/components/pagescene/src/lib/engine/editor.ts) · [Camera defaults](../../../../../frontend/libs/components/pagescene/src/lib/PageSceneStore.ts)
- Object fields, primitive identifiers, old media type, and bone pose. [Object proxy](../../../../../frontend/libs/components/pagescene/src/lib/proxy/storyteller_proxy_3d_object.ts) · [Scene proxy](../../../../../frontend/libs/components/pagescene/src/lib/proxy/storyteller_proxy_scene.ts) · [Primitive setup](../../../../../frontend/libs/components/pagescene/src/lib/actions/addShape.ts) · [Bone pose helper](../../../../../frontend/libs/components/pagescene/src/lib/engine/KinHelpers/BoneJSONHelper.ts)
- Keyframe and clip references. [Timeline types](../../../../../frontend/libs/components/pagescene/src/lib/engine/timeline/types.ts) · [Transform snapshots](../../../../../frontend/libs/components/pagescene/src/lib/engine/editor/actions/snapshots.ts)

Run these from the repository root to regenerate and then verify the files.

```powershell
python crates/desktop/artcraft_stage/tests/fixtures/generate.py
python crates/desktop/artcraft_stage/tests/fixtures/generate.py --check
```
