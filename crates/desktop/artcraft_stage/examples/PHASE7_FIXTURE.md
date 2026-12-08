# Stage still capture fixture

`distinct-cameras.stage.json` is an original ArtCraft test scene made by `phase7_fixture.rs`. It uses ArtCraft's box and sphere primitives, solid RGB colors chosen for the fixture, and explicit camera coordinates. The generator and resulting scene are offered under `MIT OR Apache-2.0`. [Generator](phase7_fixture.rs)

Generate the project in the ignored QA directory from the repository root.

```powershell
cargo run --locked -p artcraft_stage --example phase7_fixture -- artcraft-acme/target/phase7-qa/fixtures
```

The opening orbit view should show a cyan box near the center and an amber sphere to its left. The document's **Center shot** camera faces local −Z from directly in front of the box. Its 63 mm focal length and 731 × 447 output frame place the cyan box near the center of the still and the amber sphere outside the shot. The odd width exercises readback row alignment. Use the orbit view to verify that both objects remain in the scene, then compare the render-camera preview and exported still.
