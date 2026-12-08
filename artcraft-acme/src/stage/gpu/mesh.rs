use std::mem::size_of;
use std::ops::Range;

use artcraft_stage::PrimitiveKind;
use bytemuck::{Pod, Zeroable};
use glam::Vec3;
use wgpu::util::DeviceExt;

use super::{RenderObject, linear_color};

const RADIAL_SEGMENTS: u32 = 32;
const SPHERE_RINGS: u32 = 20;
const VERTEX_ATTRIBUTES: [wgpu::VertexAttribute; 2] = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3];
const INSTANCE_ATTRIBUTES: [wgpu::VertexAttribute; 8] = wgpu::vertex_attr_array![
  2 => Float32x4, 3 => Float32x4, 4 => Float32x4, 5 => Float32x4,
  6 => Float32x3, 7 => Float32x3, 8 => Float32x3, 9 => Float32x4
];

pub(super) const SHAPES: [PrimitiveKind; 4] =
  [PrimitiveKind::Box, PrimitiveKind::Sphere, PrimitiveKind::Plane, PrimitiveKind::Cylinder];

pub(super) const MESH_LAYOUT: [wgpu::VertexBufferLayout<'static>; 2] = [
  wgpu::VertexBufferLayout {
    array_stride: size_of::<MeshVertex>() as u64,
    step_mode: wgpu::VertexStepMode::Vertex,
    attributes: &VERTEX_ATTRIBUTES,
  },
  wgpu::VertexBufferLayout {
    array_stride: size_of::<MeshInstance>() as u64,
    step_mode: wgpu::VertexStepMode::Instance,
    attributes: &INSTANCE_ATTRIBUTES,
  },
];

pub(super) struct Mesh {
  vertices: wgpu::Buffer,
  indices: wgpu::Buffer,
  index_count: u32,
}

#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
pub(super) struct MeshInstance {
  world: [[f32; 4]; 4],
  normal: [[f32; 3]; 3],
  color: [f32; 4],
}

#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
struct MeshVertex {
  position: [f32; 3],
  normal: [f32; 3],
}

impl Mesh {
  pub(super) fn primitives(device: &wgpu::Device) -> [Self; SHAPES.len()] {
    [cube(), sphere(), plane(), cylinder()].map(|(vertices, indices)| Self {
      vertices: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("Stage mesh vertices"),
        contents: bytemuck::cast_slice(&vertices),
        usage: wgpu::BufferUsages::VERTEX,
      }),
      indices: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("Stage mesh indices"),
        contents: bytemuck::cast_slice(&indices),
        usage: wgpu::BufferUsages::INDEX,
      }),
      index_count: indices.len() as u32,
    })
  }

  pub(super) fn draw(&self, pass: &mut wgpu::RenderPass<'_>, instances: Range<u32>) {
    if !instances.is_empty() {
      pass.set_vertex_buffer(0, self.vertices.slice(..));
      pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
      pass.draw_indexed(0..self.index_count, 0, instances);
    }
  }
}

impl MeshInstance {
  pub(super) fn new(object: &RenderObject) -> Self {
    let (normal, _) = normal_transform(&object.matrix);
    Self { world: object.matrix, normal, color: linear_color(object.color) }
  }
}

pub(super) fn normal_transform(matrix: &[[f32; 4]; 4]) -> ([[f32; 3]; 3], f32) {
  // Give the cofactors a common scale to avoid overflow. Unlike matrix
  // inversion, they still resolve normals on a plane flattened along one axis.
  let [a, b, c] = [0, 1, 2].map(|column| {
    let [x, y, z, _] = matrix[column];
    Vec3::new(x, y, z)
  });
  let common_scale = a.abs().max(b.abs()).max(c.abs()).max_element().max(f32::MIN_POSITIVE);
  let [a, b, c] = [a, b, c].map(|axis| axis / common_scale);
  let cross = b.cross(c);
  let handedness = if a.dot(cross) < 0.0 { -1.0 } else { 1.0 };
  let normal = [cross, c.cross(a), a.cross(b)].map(|axis| (axis * handedness).to_array());
  (normal, handedness)
}

fn cube() -> (Vec<MeshVertex>, Vec<u32>) {
  let mut vertices = Vec::new();
  let mut indices = Vec::new();
  for (normal, right, up) in [
    (Vec3::X, -Vec3::Z, Vec3::Y),
    (-Vec3::X, Vec3::Z, Vec3::Y),
    (Vec3::Y, Vec3::X, -Vec3::Z),
    (-Vec3::Y, Vec3::X, Vec3::Z),
    (Vec3::Z, Vec3::X, Vec3::Y),
    (-Vec3::Z, -Vec3::X, Vec3::Y),
  ] {
    let first = vertices.len() as u32;
    for (x, y) in [(-0.5, -0.5), (0.5, -0.5), (0.5, 0.5), (-0.5, 0.5)] {
      vertices
        .push(MeshVertex { position: (normal * 0.5 + right * x + up * y).to_array(), normal: normal.to_array() });
    }
    indices.extend([0, 1, 2, 0, 2, 3].map(|index| first + index));
  }
  (vertices, indices)
}

fn sphere() -> (Vec<MeshVertex>, Vec<u32>) {
  let mut vertices = Vec::new();
  let mut indices = Vec::new();
  let row_width = RADIAL_SEGMENTS + 1;
  for ring in 0..=SPHERE_RINGS {
    let latitude = std::f32::consts::PI * ring as f32 / SPHERE_RINGS as f32;
    let (sin_lat, cos_lat) = latitude.sin_cos();
    for step in 0..=RADIAL_SEGMENTS {
      let (sin_lon, cos_lon) = radial_angle(step).sin_cos();
      let normal = Vec3::new(sin_lat * cos_lon, cos_lat, sin_lat * sin_lon);
      vertices.push(MeshVertex { position: (normal * 0.5).to_array(), normal: normal.to_array() });
      if ring < SPHERE_RINGS && step < RADIAL_SEGMENTS {
        let i = ring * row_width + step;
        indices.extend([i, i + 1, i + row_width + 1, i, i + row_width + 1, i + row_width]);
      }
    }
  }
  (vertices, indices)
}

fn plane() -> (Vec<MeshVertex>, Vec<u32>) {
  let vertices = [[-0.5, 0.0, -0.5], [-0.5, 0.0, 0.5], [0.5, 0.0, 0.5], [0.5, 0.0, -0.5]];
  (
    vertices.into_iter().map(|position| MeshVertex { position, normal: [0.0, 1.0, 0.0] }).collect(),
    vec![0, 1, 2, 0, 2, 3],
  )
}

fn cylinder() -> (Vec<MeshVertex>, Vec<u32>) {
  let mut vertices = Vec::new();
  let mut indices = Vec::new();
  for step in 0..RADIAL_SEGMENTS {
    let (sin, cos) = radial_angle(step).sin_cos();
    for y in [-0.5, 0.5] {
      vertices.push(MeshVertex { position: [0.5 * cos, y, 0.5 * sin], normal: [cos, 0.0, sin] });
    }
    let i = step * 2;
    let next = (step + 1) % RADIAL_SEGMENTS * 2;
    indices.extend([i, i + 1, next + 1, i, next + 1, next]);
  }
  for (y, normal_y) in [(-0.5, -1.0), (0.5, 1.0)] {
    let center = vertices.len() as u32;
    let normal = [0.0, normal_y, 0.0];
    vertices.push(MeshVertex { position: [0.0, y, 0.0], normal });
    for step in 0..RADIAL_SEGMENTS {
      let (sin, cos) = radial_angle(step).sin_cos();
      vertices.push(MeshVertex { position: [0.5 * cos, y, 0.5 * sin], normal });
      let current = center + 1 + step;
      let next = center + 1 + (step + 1) % RADIAL_SEGMENTS;
      if normal_y > 0.0 {
        indices.extend([center, next, current]);
      } else {
        indices.extend([center, current, next]);
      }
    }
  }
  (vertices, indices)
}

fn radial_angle(step: u32) -> f32 {
  std::f32::consts::TAU * step as f32 / RADIAL_SEGMENTS as f32
}
