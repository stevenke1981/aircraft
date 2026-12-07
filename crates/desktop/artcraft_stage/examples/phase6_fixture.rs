//! Generate original GLB and Stage fixtures into a directory selected by the operator.

use std::borrow::Cow;
use std::env;
use std::error::Error;
use std::f32::consts::{PI, TAU};
use std::fs;
use std::path::{Path, PathBuf};

use artcraft_stage::asset::{AssetVertex, DecodedAsset, decode_glb};
use artcraft_stage::{AssetReference, NodeKind, StageDocument, StageMaterial, StageNode, Transform};
use gltf::binary::{Glb, Header};
use serde_json::{Value, json};

const PYLON: &str = "pylon.glb";
const WORKSHOP: &str = "workshop.glb";
const INSTANCES: usize = 20;

const PROFILE: [Ring; 5] = [
  Ring { y: 0.0, radius: 0.57 },
  Ring { y: 0.20, radius: 0.46 },
  Ring { y: 1.07, radius: 0.34 },
  Ring { y: 1.23, radius: 0.50 },
  Ring { y: 1.54, radius: 0.29 },
];
const RIDGES: [f32; 4] = [0.047, -0.026, 0.021, 0.062];

struct Resolution {
  sides: usize,
  rings: usize,
  texture: u32,
  eight_images: bool,
}

#[derive(Clone, Copy)]
struct Ring {
  y: f32,
  radius: f32,
}

#[derive(Default)]
struct Shape {
  vertices: Vec<AssetVertex>,
  indices: Vec<u32>,
}

#[derive(Default)]
struct Builder {
  binary: Vec<u8>,
  views: Vec<Value>,
  accessors: Vec<Value>,
  primitives: Vec<Value>,
  materials: Vec<Value>,
  images: Vec<Value>,
  textures: Vec<Value>,
}

fn main() -> Result<(), Box<dyn Error>> {
  let mut arguments = env::args_os().skip(1);
  let folder = arguments.next().map(PathBuf::from).ok_or("Supply an output directory for the generated fixtures")?;
  if arguments.next().is_some() {
    return Err("Supply exactly one output directory".into());
  }
  fs::create_dir_all(&folder)?;

  let small = build_pylon(Resolution { sides: 36, rings: 4, texture: 256, eight_images: false })?;
  let performance = build_pylon(Resolution { sides: 96, rings: 15, texture: 1024, eight_images: true })?;
  let small_info = decode_glb(&small)?;
  let performance_info = decode_glb(&performance)?;
  let triangles = INSTANCES * performance_info.triangle_count;
  if !(200_000..=250_000).contains(&triangles) || performance_info.textures.len() != 8 {
    return Err("The performance fixture is outside its declared workload range".into());
  }

  fs::write(folder.join(PYLON), &small)?;
  fs::write(folder.join(WORKSHOP), &performance)?;
  write_project(
    &folder,
    "pylon.stage.json",
    vec![asset_node(0, "Signal pylon".into(), PYLON, Transform::default())],
  )?;
  write_project(
    &folder,
    "missing.stage.json",
    vec![asset_node(0, "Missing pylon".into(), "missing-pylon.glb", Transform::default())],
  )?;
  write_project(&folder, "workshop.stage.json", workshop())?;
  let manifest = json!({
    "version": 1,
    "generator": "crates/desktop/artcraft_stage/examples/phase6_fixture.rs",
    "license": "MIT OR Apache-2.0",
    "assets": [description(PYLON, small.len(), &small_info), description(WORKSHOP, performance.len(), &performance_info)],
    "performance": {"project": "workshop.stage.json", "visibleInstances": INSTANCES, "triangles": triangles},
  });
  fs::write(folder.join("manifest.json"), serde_json::to_vec_pretty(&manifest)?)?;
  Ok(())
}

fn build_pylon(resolution: Resolution) -> Result<Vec<u8>, Box<dyn Error>> {
  let mut model = Builder::default();
  let image_count = if resolution.eight_images { 8 } else { 6 };
  for index in 0..image_count {
    // The small pylon uses the first four base maps, one B/G data map, and one normal map.
    let texture = if resolution.eight_images || index != 5 { index } else { 6 };
    let png = texture_png(texture, resolution.texture)?;
    model.image(&png);
  }
  for (section, [a, b]) in PROFILE.windows(2).map(|pair| [pair[0], pair[1]]).enumerate() {
    let mut shape = band(a, b, RIDGES[section], &resolution);
    if section == 0 {
      cap(&mut shape, a, resolution.sides, false);
    }
    if section + 2 == PROFILE.len() {
      cap(&mut shape, b, resolution.sides, true);
    }
    model.shape(&shape, section);
    let (data, normal) = if resolution.eight_images { (4 + section % 2, 6 + section % 2) } else { (4, 5) };
    model.materials.push(json!({
      "pbrMetallicRoughness": {
        "baseColorTexture": {"index": section},
        "metallicRoughnessTexture": {"index": data},
        "metallicFactor": if section == 1 { 0.28 } else { 0.6 },
        "roughnessFactor": if section == 2 { 0.67 } else { 0.84 }
      },
      "normalTexture": {"index": normal, "scale": if section == 1 { 0.49 } else { 0.33 }}
    }));
  }
  model.glb()
}

fn band(start: Ring, end: Ring, ridge: f32, resolution: &Resolution) -> Shape {
  let mut shape = Shape::default();
  for ring in 0..=resolution.rings {
    let v = ring as f32 / resolution.rings as f32;
    let y = start.y + (end.y - start.y) * v;
    let wave = PI * v;
    let radius = start.radius + (end.radius - start.radius) * v + ridge * wave.sin();
    let slope = (end.radius - start.radius + ridge * PI * wave.cos()) / (end.y - start.y);
    let inverse = 1.0 / (1.0 + slope * slope).sqrt();
    for step in 0..=resolution.sides {
      let u = step as f32 / resolution.sides as f32;
      let (sin, cos) = (u * TAU).sin_cos();
      shape.vertices.push(AssetVertex {
        position: [cos * radius, y, sin * radius],
        normal: [cos * inverse, -slope * inverse, sin * inverse],
        uv: [u, v],
        tangent: [-sin, 0.0, cos, -1.0],
      });
      if ring < resolution.rings && step < resolution.sides {
        let a = (ring * (resolution.sides + 1) + step) as u32;
        let above = a + resolution.sides as u32 + 1;
        shape.indices.extend_from_slice(&[a, above, a + 1, a + 1, above, above + 1]);
      }
    }
  }
  shape
}

fn cap(shape: &mut Shape, ring: Ring, sides: usize, top: bool) {
  let centre = shape.vertices.len() as u32;
  let normal = [0.0, if top { 1.0 } else { -1.0 }, 0.0];
  let tangent = [1.0, 0.0, 0.0, if top { -1.0 } else { 1.0 }];
  shape.vertices.push(AssetVertex { position: [0.0, ring.y, 0.0], normal, uv: [0.5, 0.5], tangent });
  for step in 0..sides {
    let (sin, cos) = (step as f32 * TAU / sides as f32).sin_cos();
    shape.vertices.push(AssetVertex {
      position: [cos * ring.radius, ring.y, sin * ring.radius],
      normal,
      uv: [cos * 0.5 + 0.5, sin * 0.5 + 0.5],
      tangent,
    });
    let first = centre + 1 + step as u32;
    let next = centre + 1 + ((step + 1) % sides) as u32;
    let edge = if top { [next, first] } else { [first, next] };
    shape.indices.extend_from_slice(&[centre, edge[0], edge[1]]);
  }
}

fn texture_png(texture: usize, width: u32) -> Result<Vec<u8>, Box<dyn Error>> {
  let mut rgb = Vec::with_capacity(3 * width as usize * width as usize);
  for row in 0..width {
    for column in 0..width {
      rgb.extend_from_slice(&pixel(texture, column as f32 / width as f32, row as f32 / width as f32));
    }
  }
  let mut bytes = Vec::new();
  let mut encoder = png::Encoder::new(&mut bytes, width, width);
  encoder.set_color(png::ColorType::Rgb);
  encoder.set_depth(png::BitDepth::Eight);
  let mut writer = encoder.write_header()?;
  writer.write_image_data(&rgb)?;
  writer.finish()?;
  Ok(bytes)
}

fn pixel(texture: usize, u: f32, v: f32) -> [u8; 3] {
  let facet = (u * 12.0).fract();
  let border = !(0.06..=0.94).contains(&v);
  let vent = (0.38..=0.62).contains(&facet) && (0.11..=0.89).contains(&(v * 6.0).fract());
  let bands = (TAU * v * 8.0).sin();
  let tint = 1.0 + 0.035 * bands;
  let shade = |color: [f32; 3]| color.map(|channel| (channel * tint).round().clamp(0.0, 255.0) as u8);
  match texture {
    0 if border => shade([52.0, 59.0, 68.0]),
    0 => shade([76.0, 85.0, 95.0]),
    1 if border => shade([27.0, 76.0, 83.0]),
    1 if vent => shade([32.0, 102.0, 105.0]),
    1 => shade([64.0, 173.0, 166.0]),
    2 if !(0.21..=0.79).contains(&v) => shade([142.0, 84.0, 42.0]),
    2 if (u * 16.0).fract() < 0.13 => shade([112.0, 68.0, 42.0]),
    2 => shade([231.0, 162.0, 75.0]),
    3 if (0.28..=0.61).contains(&v) && (0.26..=0.74).contains(&facet) => shade([148.0, 211.0, 205.0]),
    3 => shade([48.0, 68.0, 76.0]),
    4 => [0, (177.0 + 17.0 * bands) as u8, 109],
    5 => [0, (111.0 + 15.0 * bands) as u8, 184],
    _ => {
      let x = (TAU * u * if texture == 6 { 12.0 } else { 20.0 }).cos() * 0.17;
      let y = (TAU * v * if texture == 6 { 8.0 } else { 14.0 }).cos() * 0.12;
      let z = (1.0 - x * x - y * y).sqrt();
      [x, y, z].map(|channel| ((channel * 0.5 + 0.5) * 255.0).round() as u8)
    },
  }
}

impl Builder {
  fn image(&mut self, png: &[u8]) {
    let view = self.view(png, None);
    self.textures.push(json!({"source": self.images.len()}));
    self.images.push(json!({"bufferView": view, "mimeType": "image/png"}));
  }

  fn shape(&mut self, shape: &Shape, material: usize) {
    let mut indexed = Vec::with_capacity(4 * shape.indices.len());
    for index in &shape.indices {
      indexed.extend_from_slice(&index.to_le_bytes());
    }
    let mut interleaved = Vec::with_capacity(48 * shape.vertices.len());
    let mut min = [f32::INFINITY; 3];
    let mut max = [f32::NEG_INFINITY; 3];
    for vertex in &shape.vertices {
      for (axis, position) in vertex.position.into_iter().enumerate() {
        min[axis] = min[axis].min(position);
        max[axis] = max[axis].max(position);
      }
      for value in vertex.position.into_iter().chain(vertex.normal).chain(vertex.uv).chain(vertex.tangent) {
        interleaved.extend_from_slice(&value.to_le_bytes());
      }
    }
    let view = self.view(&interleaved, Some(48));
    let position = self.float_accessor(view, 0, shape.vertices.len(), "VEC3");
    self.accessors[position]["min"] = json!(min);
    self.accessors[position]["max"] = json!(max);
    let normal = self.float_accessor(view, 12, shape.vertices.len(), "VEC3");
    let uv = self.float_accessor(view, 24, shape.vertices.len(), "VEC2");
    let tangent = self.float_accessor(view, 32, shape.vertices.len(), "VEC4");
    let index_view = self.view(&indexed, None);
    let indices = self.accessors.len();
    self
      .accessors
      .push(json!({"bufferView": index_view, "componentType": 5125, "count": shape.indices.len(), "type": "SCALAR"}));
    self.primitives.push(json!({"attributes": {"POSITION": position, "NORMAL": normal, "TEXCOORD_0": uv, "TANGENT": tangent}, "indices": indices, "material": material}));
  }

  fn glb(self) -> Result<Vec<u8>, Box<dyn Error>> {
    let root = json!({
      "asset": {"version": "2.0", "generator": "ArtCraft original Phase 6 fixtures"},
      "scene": 0, "scenes": [{"nodes": [0]}], "nodes": [{"mesh": 0}],
      "buffers": [{"byteLength": self.binary.len()}], "bufferViews": self.views,
      "accessors": self.accessors, "meshes": [{"primitives": self.primitives}],
      "materials": self.materials, "images": self.images, "textures": self.textures,
    });
    let glb = Glb {
      header: Header { magic: *b"glTF", version: 2, length: 0 },
      json: Cow::Owned(serde_json::to_vec(&root)?),
      bin: Some(Cow::Owned(self.binary)),
    };
    Ok(glb.to_vec()?)
  }

  fn view(&mut self, bytes: &[u8], stride: Option<usize>) -> usize {
    let start = self.binary.len().next_multiple_of(4);
    self.binary.resize(start, 0);
    self.binary.extend_from_slice(bytes);
    let mut view = json!({"buffer": 0, "byteOffset": start, "byteLength": bytes.len()});
    if let Some(stride) = stride {
      view["byteStride"] = json!(stride);
    }
    self.views.push(view);
    self.views.len() - 1
  }

  fn float_accessor(&mut self, view: usize, offset: usize, count: usize, kind: &str) -> usize {
    self
      .accessors
      .push(json!({"bufferView": view, "byteOffset": offset, "componentType": 5126, "count": count, "type": kind}));
    self.accessors.len() - 1
  }
}

fn workshop() -> Vec<StageNode> {
  (0..INSTANCES)
    .map(|index| {
      let column = index % 5;
      let row = index / 5;
      let offset = if row.is_multiple_of(2) { -0.32 } else { 0.32 };
      let transform = Transform {
        position: [(column as f64 - 2.0) * 2.65 + offset, 0.0, (row as f64 - 1.5) * 2.88],
        rotation: [0.0, (column as f64 * 0.37 + row as f64 * 0.19), 0.0],
        ..Transform::default()
      };
      asset_node(index, format!("Workshop pylon {:02}", index + 1), WORKSHOP, transform)
    })
    .collect()
}

fn asset_node(index: usize, name: String, path: &str, transform: Transform) -> StageNode {
  StageNode {
    id: format!("fixture-pylon-{}", index + 1),
    name,
    maybe_parent: None,
    transform,
    visible: true,
    locked: false,
    material: StageMaterial::default(),
    kind: NodeKind::Asset { reference: AssetReference::LocalPath(path.into()) },
  }
}

fn write_project(folder: &Path, name: &str, nodes: Vec<StageNode>) -> Result<(), Box<dyn Error>> {
  let document = StageDocument::from_parts(nodes, Vec::new(), None)?;
  fs::write(folder.join(name), document.to_json()?)?;
  Ok(())
}

fn description(name: &str, bytes: usize, asset: &DecodedAsset) -> Value {
  json!({
    "file": name, "fileBytes": bytes, "decodedBytes": asset.byte_size(), "triangles": asset.triangle_count,
    "textureDimensions": asset.textures.iter().map(|image| [image.width, image.height]).collect::<Vec<_>>(),
    "bounds": {"min": asset.bounds.min, "max": asset.bounds.max},
  })
}
