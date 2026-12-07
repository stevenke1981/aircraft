use std::borrow::Cow;

use artcraft_stage::asset::{AssetError, MAX_GLB_BYTES, decode_glb};
use glam::Vec3;
use gltf::binary::{Glb, Header};
use image::ImageEncoder;
use serde_json::{Value, json};

#[test]
fn glb_preserves_metres_and_mirrored_hierarchy() {
  let mut model = Fixture::triangle();
  model.json["nodes"] = json!([
    {"children": [1], "translation": [2.0, -3.0, 4.0], "scale": [2.0, 3.0, 1.0]},
    {"mesh": 0, "translation": [0.0, 1.0, 0.0], "scale": [-1.0, 1.0, 1.0]},
  ]);
  let asset = decode_glb(&model.bytes()).unwrap();
  let mesh = &asset.meshes[0];
  point_near(asset.bounds.min, [-2.0, 0.0, 4.0]);
  point_near(asset.bounds.max, [2.0, 3.0, 4.0]);
  assert_eq!(asset.triangle_count, mesh.indices.len() / 3);
  let corners = mesh.indices.iter().map(|&index| mesh.vertices[index as usize].position).collect::<Vec<_>>();
  let a = Vec3::from_array(corners[0]);
  let b = Vec3::from_array(corners[1]);
  let c = Vec3::from_array(corners[2]);
  let face_normal = (b - a).cross(c - a).normalize();
  assert!(face_normal.dot(Vec3::from_array(mesh.vertices[0].normal)) > 0.999);
  for vertex in &mesh.vertices {
    point_near(vertex.normal, [0.0, 0.0, 1.0]);
    assert!(vertex.tangent[0] < -0.999);
    assert!(vertex.tangent[3] < 0.0);
  }
}

#[test]
fn glb_retains_pbr_texture_roles_and_deduplicates_the_embedded_source() {
  let mut model = Fixture::triangle();
  let pixel = [235, 108, 42, 127];
  let pixels = pixel.repeat(4);
  let base = model.image(&png(2, 2, &pixels), "image/png");
  let mut jpeg = Vec::new();
  image::codecs::jpeg::JpegEncoder::new(&mut jpeg)
    .write_image(&[128, 128, 252].repeat(4), 2, 2, image::ExtendedColorType::Rgb8)
    .unwrap();
  let normal = model.image(&jpeg, "image/jpeg");
  model.json["textures"] = json!([{"source": base}, {"source": base}, {"source": normal}]);
  model.json["materials"] = json!([{
    "pbrMetallicRoughness": {
      "baseColorFactor": [0.2, 0.35, 0.7, 0.8], "metallicFactor": 0.83, "roughnessFactor": 0.24,
      "baseColorTexture": {"index": 0}, "metallicRoughnessTexture": {"index": 1},
    },
    "normalTexture": {"index": 2, "scale": 0.64},
    "alphaMode": "MASK", "alphaCutoff": 0.45, "doubleSided": true,
  }]);
  model.json["meshes"][0]["primitives"][0]["material"] = json!(0);

  let asset = decode_glb(&model.bytes()).unwrap();
  let material = &asset.materials[asset.meshes[0].material];
  assert!(material.double_sided);
  assert!((material.alpha_cutoff.unwrap() - 0.45).abs() < 1e-6);
  assert!(material.metallic > material.roughness);
  assert!(material.base_color[0] < material.base_color[2]);
  assert!((material.normal_scale - 0.64).abs() < 1e-6);
  assert_eq!(material.maybe_base_color, material.maybe_metallic_roughness);
  assert_ne!(material.maybe_base_color, material.maybe_normal);
  let color = &asset.textures[material.maybe_base_color.unwrap()];
  let normal = &asset.textures[material.maybe_normal.unwrap()];
  assert_eq!(asset.textures.len(), 2);
  assert_eq!((color.width, color.height), (normal.width, normal.height));
  assert_eq!(&color.rgba[..4], &pixel);
  assert!(normal.rgba[2] > normal.rgba[0]);
  assert!(asset.byte_size() > color.rgba.len() + normal.rgba.len());
}

#[test]
fn glb_reads_sparse_overrides_and_computes_face_normals() {
  let mut model = Fixture::triangle();
  let mut values = Vec::new();
  for value in [4.0f32, 0.0, 0.0] {
    values.extend_from_slice(&value.to_le_bytes());
  }
  model.sparse(0, &[1], &values);
  model.json["meshes"][0]["primitives"][0]["attributes"] = json!({"POSITION": 0});
  let asset = decode_glb(&model.bytes()).unwrap();
  let mesh = &asset.meshes[0];
  assert_eq!(mesh.vertices.len(), mesh.indices.len());
  assert!(asset.bounds.max[0] > asset.bounds.max[1] * 2.0);
  for vertex in &mesh.vertices {
    point_near(vertex.normal, [0.0, 0.0, 1.0]);
  }
}

#[test]
fn glb_rejects_malformed_envelopes_layouts_and_graphs_without_panicking() {
  let model = Fixture::triangle().bytes();
  for end in 0..model.len() {
    assert!(decode_glb(&model[..end]).is_err(), "prefix ending at {end}");
  }
  let mut short_header_length = model.clone();
  short_header_length[8..12].copy_from_slice(&0u32.to_le_bytes());
  assert!(matches!(decode_glb(&short_header_length), Err(AssetError::Invalid(_))));

  type MalformedCase = (&'static str, fn(&mut Fixture));
  let cases: [MalformedCase; 12] = [
    ("bad POSITION index", |model| model.json["meshes"][0]["primitives"][0]["attributes"]["POSITION"] = json!(999)),
    ("zero element count", |model| model.json["accessors"][0]["count"] = json!(0)),
    ("large stride", |model| model.json["bufferViews"][0]["byteStride"] = json!(u64::MAX)),
    ("short stride", |model| model.json["bufferViews"][0]["byteStride"] = json!(8)),
    ("out-of-range vertex index", |model| model.binary[144..148].copy_from_slice(&7u32.to_le_bytes())),
    ("overflowing view offset", |model| model.json["bufferViews"][0]["byteOffset"] = json!(u64::MAX)),
    ("misaligned accessor", |model| model.json["accessors"][0]["byteOffset"] = json!(1)),
    ("invalid vertex float", |model| model.binary[0..4].copy_from_slice(&f32::NAN.to_le_bytes())),
    ("node cycle", |model| model.json["nodes"][0]["children"] = json!([0])),
    ("duplicate scene root", |model| model.json["scenes"][0]["nodes"] = json!([0, 0])),
    ("sparse indices out of order", |model| model.sparse(0, &[2, 0], &[0; 24])),
    ("sparse index out of bounds", |model| model.sparse(0, &[3], &[0; 12])),
  ];
  for (label, mutate) in cases {
    let mut model = Fixture::triangle();
    mutate(&mut model);
    assert!(matches!(decode_glb(&model.bytes()), Err(AssetError::Invalid(_))), "{label}");
  }
}

#[test]
fn glb_enforces_work_limits_before_resolving_meshes_or_textures() {
  let oversized = vec![0; MAX_GLB_BYTES + 1];
  over_limit(&oversized, "file bytes");

  let mut sources = Fixture::triangle();
  sources.sparse(0, &[0], &[0; 12]);
  sources.json["accessors"][0]["count"] = json!(400_000);
  let accessor = sources.json["accessors"][0].as_object_mut().unwrap();
  accessor.remove("bufferView");
  sources.json["meshes"][0]["primitives"][0]["attributes"] = json!({"POSITION": 0});
  sources.json["nodes"] = json!([{"mesh": 0}, {"mesh": 0}]);
  sources.json["scenes"][0]["nodes"] = json!([0, 1]);
  over_limit(&sources.bytes(), "source vertex reads");

  let mut triangle_load = Fixture::triangle();
  let indices: Vec<_> = [0u32, 1, 2].into_iter().flat_map(u32::to_le_bytes).collect();
  let triangle_view = triangle_load.view(&indices.repeat(130_000));
  triangle_load.json["accessors"][4]["bufferView"] = json!(triangle_view);
  triangle_load.json["accessors"][4]["count"] = json!(390_000);
  triangle_load.json["nodes"] = sources.json["nodes"].clone();
  triangle_load.json["scenes"] = sources.json["scenes"].clone();
  over_limit(&triangle_load.bytes(), "baked triangles");

  let mut compressed = Fixture::triangle();
  let view = compressed.view(&vec![0; 1024 * 1024]);
  compressed.json["images"] = Value::Array(vec![json!({"bufferView": view, "mimeType": "image/png"}); 65]);
  over_limit(&compressed.bytes(), "compressed image bytes across image records");

  let mut dimensions = Fixture::triangle();
  let wide = dimensions.image(&png(4097, 1, &vec![0; 4097 * 4]), "image/png");
  dimensions.use_color_image(wide);
  over_limit(&dimensions.bytes(), "texture edge pixels");
}

#[test]
fn glb_names_unsupported_features_instead_of_dropping_them() {
  let mut uri = Fixture::triangle();
  uri.json["images"] = json!([{"uri": "reference.png"}]);
  assert!(matches!(decode_glb(&uri.bytes()), Err(AssetError::Unsupported(detail)) if detail.contains("URI")));

  let mut extension = Fixture::triangle();
  extension.json["extensionsRequired"] = json!(["KHR_draco_mesh_compression"]);
  assert!(
    matches!(decode_glb(&extension.bytes()), Err(AssetError::Unsupported(detail)) if detail.contains("KHR_draco"))
  );

  let mut blend = Fixture::triangle();
  blend.json["materials"] = json!([{"alphaMode": "BLEND"}]);
  blend.json["meshes"][0]["primitives"][0]["material"] = json!(0);
  assert!(matches!(decode_glb(&blend.bytes()), Err(AssetError::Unsupported(detail)) if detail.contains("blending")));
}

struct Fixture {
  json: Value,
  binary: Vec<u8>,
}

impl Fixture {
  fn triangle() -> Self {
    let mut binary = Vec::new();
    for (position, uv) in
      [([0.0f32, 0.0, 0.0], [0.0f32, 0.0]), ([2.0, 0.0, 0.0], [1.0, 0.0]), ([0.0, 1.0, 0.0], [0.0, 1.0])]
    {
      for value in position.into_iter().chain([0.0, 0.0, 1.0]).chain(uv).chain([1.0, 0.0, 0.0, 1.0]) {
        binary.extend_from_slice(&value.to_le_bytes());
      }
    }
    for index in 0..3u32 {
      binary.extend_from_slice(&index.to_le_bytes());
    }
    let json = json!({
      "asset": {"version": "2.0"}, "scene": 0, "scenes": [{ "nodes": [0] }], "nodes": [{ "mesh": 0 }],
      "buffers": [{}], "bufferViews": [
        {"buffer": 0, "byteLength": 144, "byteStride": 48},
        {"buffer": 0, "byteOffset": 144, "byteLength": 12},
      ],
      "accessors": [
        {"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3", "min": [0, 0, 0], "max": [2, 1, 0]},
        {"bufferView": 0, "byteOffset": 12, "componentType": 5126, "count": 3, "type": "VEC3"},
        {"bufferView": 0, "byteOffset": 24, "componentType": 5126, "count": 3, "type": "VEC2"},
        {"bufferView": 0, "byteOffset": 32, "componentType": 5126, "count": 3, "type": "VEC4"},
        {"bufferView": 1, "componentType": 5125, "count": 3, "type": "SCALAR"},
      ],
      "meshes": [{"primitives": [{"attributes": {"POSITION": 0, "NORMAL": 1, "TEXCOORD_0": 2, "TANGENT": 3}, "indices": 4}]}],
      "images": [],
    });
    Self { json, binary }
  }

  fn bytes(&self) -> Vec<u8> {
    let mut root = self.json.clone();
    root["buffers"][0]["byteLength"] = json!(self.binary.len());
    Glb {
      header: Header { magic: *b"glTF", version: 2, length: 0 },
      json: Cow::Owned(serde_json::to_vec(&root).unwrap()),
      bin: Some(Cow::Borrowed(&self.binary)),
    }
    .to_vec()
    .unwrap()
  }

  fn view(&mut self, data: &[u8]) -> usize {
    let offset = self.binary.len().next_multiple_of(4);
    self.binary.resize(offset, 0);
    self.binary.extend_from_slice(data);
    let views = self.json["bufferViews"].as_array_mut().unwrap();
    views.push(json!({"buffer": 0, "byteLength": data.len(), "byteOffset": offset}));
    views.len() - 1
  }

  fn image(&mut self, data: &[u8], mime_type: &str) -> usize {
    let view = self.view(data);
    let images = self.json["images"].as_array_mut().unwrap();
    images.push(json!({"bufferView": view, "mimeType": mime_type}));
    images.len() - 1
  }

  fn use_color_image(&mut self, image: usize) {
    self.json["textures"] = json!([{"source": image}]);
    self.json["materials"] = json!([{"pbrMetallicRoughness": {"baseColorTexture": {"index": 0}}}]);
    self.json["meshes"][0]["primitives"][0]["material"] = json!(0);
  }

  fn sparse(&mut self, accessor: usize, indices: &[u8], values: &[u8]) {
    let indices_view = self.view(indices);
    let values_view = self.view(values);
    self.json["accessors"][accessor]["sparse"] = json!({
      "count": indices.len(), "indices": {"bufferView": indices_view, "componentType": 5121},
      "values": {"bufferView": values_view},
    });
  }
}

fn png(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
  let mut out = Vec::new();
  let mut encoder = png::Encoder::new(&mut out, width, height);
  encoder.set_color(png::ColorType::Rgba);
  encoder.set_depth(png::BitDepth::Eight);
  let mut writer = encoder.write_header().unwrap();
  writer.write_image_data(rgba).unwrap();
  writer.finish().unwrap();
  out
}

fn point_near(actual: [f32; 3], expected: [f32; 3]) {
  assert!(Vec3::from_array(actual).distance(Vec3::from_array(expected)) < 1e-5, "{actual:?} vs {expected:?}");
}

fn over_limit(bytes: &[u8], expected: &str) {
  let result = decode_glb(bytes);
  assert!(matches!(result, Err(AssetError::TooLarge { resource, .. }) if resource == expected), "{result:?}");
}
