//! Bounded, offline decoding of embedded GLB 2.0 static meshes for Stage.

mod geometry;
mod layout;
mod surface;

use std::mem::size_of;

use thiserror::Error;

pub const MAX_GLB_BYTES: usize = 64 * 1024 * 1024;

const MAX_TRIANGLES: usize = 250_000;
const MAX_VERTICES: usize = 3 * MAX_TRIANGLES;
const MAX_PRIMITIVES: usize = 2048;
const MAX_TEXTURE_EDGE: u32 = 4096;
const MAX_TEXTURE_BYTES: usize = 64 * 1024 * 1024;

#[derive(Debug, Error)]
pub enum AssetError {
  #[error("Unsupported GLB feature. {0}")]
  Unsupported(String),
  #[error("Invalid GLB. {0}")]
  Invalid(String),
  #[error("GLB exceeds the {resource} limit of {limit}.")]
  TooLarge { resource: &'static str, limit: usize },
}

#[derive(Debug)]
pub struct DecodedAsset {
  pub meshes: Vec<AssetMesh>,
  pub materials: Vec<AssetMaterial>,
  pub textures: Vec<AssetTexture>,
  pub bounds: AssetBounds,
  pub triangle_count: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AssetBounds {
  pub min: [f32; 3],
  pub max: [f32; 3],
}

#[derive(Debug)]
pub struct AssetMesh {
  pub vertices: Vec<AssetVertex>,
  pub indices: Vec<u32>,
  pub material: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AssetVertex {
  pub position: [f32; 3],
  pub normal: [f32; 3],
  pub uv: [f32; 2],
  pub tangent: [f32; 4],
}

#[derive(Debug)]
pub struct AssetTexture {
  pub width: u32,
  pub height: u32,
  pub rgba: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AssetMaterial {
  pub base_color: [f32; 4],
  pub metallic: f32,
  pub roughness: f32,
  pub maybe_base_color: Option<usize>,
  pub maybe_metallic_roughness: Option<usize>,
  pub maybe_normal: Option<usize>,
  pub normal_scale: f32,
  pub double_sided: bool,
  pub alpha_cutoff: Option<f32>,
}

/// Decode the default GLB scene (or its first scene), preserving metres and +Y up.
/// The input is self-contained. This function never accesses files or a network.
pub fn decode_glb(bytes: &[u8]) -> Result<DecodedAsset, AssetError> {
  let (document, buffer) = layout::read(bytes)?;
  let primitives = geometry::plan(&document)?;
  let mut surface = surface::Surface::new(buffer, document.images().len(), document.materials().len());
  let mut bounds = AssetBounds { min: [f32::INFINITY; 3], max: [f32::NEG_INFINITY; 3] };
  let mut meshes = Vec::with_capacity(primitives.len());
  let mut triangle_count = 0;

  for primitive in primitives {
    let material = surface.material(primitive.source.material(), primitive.uv)?;
    let mesh = geometry::decode(primitive, buffer, material, surface.materials[material].maybe_normal.is_some())?;
    for &index in &mesh.indices {
      let vertex = mesh.vertices[index as usize];
      for (axis, value) in vertex.position.into_iter().enumerate() {
        bounds.min[axis] = bounds.min[axis].min(value);
        bounds.max[axis] = bounds.max[axis].max(value);
      }
    }
    triangle_count += mesh.indices.len() / 3;
    meshes.push(mesh);
  }

  Ok(DecodedAsset { meshes, materials: surface.materials, textures: surface.textures, bounds, triangle_count })
}

impl DecodedAsset {
  /// Retained CPU allocation estimate used by Stage's asset cache.
  pub fn byte_size(&self) -> usize {
    let mut bytes =
      size_of::<Self>() + allocation(&self.meshes) + allocation(&self.materials) + allocation(&self.textures);
    for mesh in &self.meshes {
      bytes += allocation(&mesh.vertices) + allocation(&mesh.indices);
    }
    for texture in &self.textures {
      bytes += allocation(&texture.rgba);
    }
    bytes
  }
}

fn allocation<T>(values: &Vec<T>) -> usize {
  values.capacity() * size_of::<T>()
}

fn limit(actual: usize, maximum: usize, resource: &'static str) -> Result<(), AssetError> {
  if actual > maximum {
    return Err(AssetError::TooLarge { resource, limit: maximum });
  }
  Ok(())
}

fn invalid(detail: impl Into<String>) -> AssetError {
  AssetError::Invalid(detail.into())
}

fn unsupported(detail: impl Into<String>) -> AssetError {
  AssetError::Unsupported(detail.into())
}
