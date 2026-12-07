use glam::{Mat3, Mat4, Quat, Vec2, Vec3};
use gltf::accessor::{DataType, Dimensions};
use gltf::mesh::{Mode, Semantic};
use gltf::scene::Transform;
use gltf::{Accessor, Document, Primitive};

use super::{
  AssetError, AssetMesh, AssetVertex, MAX_PRIMITIVES, MAX_TRIANGLES, MAX_VERTICES, invalid, limit, unsupported,
};

const MAX_COORDINATE: usize = 1_000_000;

pub(super) struct Part<'a> {
  pub source: Primitive<'a>,
  pub uv: bool,
  pose: Pose,
  source_vertices: usize,
  corners: usize,
  indexed: bool,
  normals: bool,
  tangents: bool,
}

#[derive(Clone, Copy)]
struct Pose {
  point: Mat4,
  normal: Mat3,
  mirror: bool,
}

pub(super) fn plan(document: &Document) -> Result<Vec<Part<'_>>, AssetError> {
  let scene = document
    .default_scene()
    .or_else(|| document.scenes().next())
    .ok_or_else(|| unsupported("The GLB has no scene to import."))?;
  let mut pending: Vec<_> = scene.nodes().map(|node| (node, Mat4::IDENTITY)).collect();
  pending.reverse();
  let mut parts = Vec::new();
  let mut triangles = 0;
  let mut vertices = 0;
  let mut source_vertices = 0;
  while let Some((node, parent)) = pending.pop() {
    let transform = parent * local_transform(node.transform(), node.index())?;
    if !transform.is_finite() {
      return Err(invalid(format!("Node {} produces a non-finite world transform.", node.index())));
    }
    let first_child = pending.len();
    pending.extend(node.children().map(|child| (child, transform)));
    pending[first_child..].reverse();

    if let Some(mesh) = node.mesh() {
      let pose = pose(transform, node.index())?;
      for primitive in mesh.primitives() {
        limit(parts.len() + 1, MAX_PRIMITIVES, "baked mesh primitives")?;
        let part = part(primitive, pose)?;
        triangles += part.corners / 3;
        vertices += if part.normals { part.source_vertices } else { part.corners };
        source_vertices += part.source_vertices;
        limit(triangles, MAX_TRIANGLES, "baked triangles")?;
        limit(vertices, MAX_VERTICES, "baked vertices")?;
        limit(source_vertices, MAX_VERTICES, "source vertex reads")?;
        parts.push(part);
      }
    }
  }
  if parts.is_empty() {
    return Err(unsupported("The GLB scene has no triangle meshes."));
  }
  Ok(parts)
}

pub(super) fn decode(
  part: Part<'_>,
  buffer: &[u8],
  material: usize,
  normal_map: bool,
) -> Result<AssetMesh, AssetError> {
  let reader = part.source.reader(|_| Some(buffer));
  let mut vertices = Vec::with_capacity(part.source_vertices);
  let positions = reader.read_positions().ok_or_else(|| invalid("Position data could not be read."))?;
  for position in positions {
    let point = part.pose.point.transform_point3(Vec3::from_array(position));
    if !point.is_finite() {
      return Err(invalid("A baked vertex position is non-finite."));
    }
    if point.abs().max_element() > MAX_COORDINATE as f32 {
      return Err(AssetError::TooLarge { resource: "vertex coordinate magnitude in metres", limit: MAX_COORDINATE });
    }
    vertices.push(AssetVertex { position: point.to_array(), normal: [0.0; 3], uv: [0.0; 2], tangent: [0.0; 4] });
  }
  check_count(vertices.len(), part.source_vertices, "position")?;
  if part.uv {
    let coordinates = reader.read_tex_coords(0).ok_or_else(|| invalid("Texture coordinates could not be read."))?;
    let coordinates = coordinates.into_f32();
    check_count(coordinates.len(), part.source_vertices, "UV")?;
    for (vertex, uv) in vertices.iter_mut().zip(coordinates) {
      if uv.iter().any(|coordinate| !coordinate.is_finite()) {
        return Err(invalid("A texture coordinate is non-finite."));
      }
      vertex.uv = uv;
    }
  }
  if part.normals {
    let normals = reader.read_normals().ok_or_else(|| invalid("Normals could not be read."))?;
    check_count(normals.len(), part.source_vertices, "normal")?;
    for (vertex, normal) in vertices.iter_mut().zip(normals) {
      vertex.normal = normalise(part.pose.normal * Vec3::from_array(normal), "normal")?.to_array();
    }
  }
  let authored_tangents = part.normals && part.tangents;
  if authored_tangents {
    let tangents = reader.read_tangents().ok_or_else(|| invalid("Tangents could not be read."))?;
    check_count(tangents.len(), part.source_vertices, "tangent")?;
    for (vertex, [x, y, z, sign]) in vertices.iter_mut().zip(tangents) {
      if sign != -1.0 && sign != 1.0 {
        return Err(invalid("Tangent handedness must be −1 or +1."));
      }
      let tangent = part.pose.point.transform_vector3(Vec3::new(x, y, z));
      let normal = Vec3::from_array(vertex.normal);
      let tangent = normalise(tangent - normal * tangent.dot(normal), "tangent")?;
      vertex.tangent = tangent.extend(if part.pose.mirror { -sign } else { sign }).to_array();
    }
  }
  let mut indices: Vec<u32> = if part.indexed {
    reader
      .read_indices()
      .ok_or_else(|| invalid("Triangle indices could not be read."))?
      .into_u32()
      .collect()
  } else {
    (0..part.source_vertices as u32).collect()
  };
  check_count(indices.len(), part.corners, "triangle index")?;
  if indices.iter().any(|&index| index as usize >= vertices.len()) {
    return Err(invalid("A triangle references a missing vertex."));
  }
  if part.pose.mirror {
    for face in indices.as_chunks_mut::<3>().0 {
      face.swap(1, 2);
    }
  }
  if !part.normals {
    vertices = with_flat_normals(&vertices, &indices);
    indices = (0..vertices.len() as u32).collect();
  }
  if !authored_tangents {
    derive_tangents(&mut vertices, &indices, normal_map)?;
  }
  Ok(AssetMesh { vertices, indices, material })
}

fn local_transform(transform: Transform, index: usize) -> Result<Mat4, AssetError> {
  match transform {
    Transform::Matrix { matrix } => {
      let matrix = Mat4::from_cols_array_2d(&matrix);
      if matrix.x_axis.w != 0.0 || matrix.y_axis.w != 0.0 || matrix.z_axis.w != 0.0 || matrix.w_axis.w != 1.0 {
        return Err(invalid(format!("Node {index} has a non-affine matrix.")));
      }
      Ok(matrix)
    },
    Transform::Decomposed { translation, rotation, scale } => {
      let rotation = Quat::from_array(rotation);
      let length = rotation.length_squared();
      if !length.is_finite() || (length - 1.0).abs() > 0.001 {
        return Err(invalid(format!("Node {index} does not have a unit quaternion.")));
      }
      Ok(Mat4::from_scale_rotation_translation(
        Vec3::from_array(scale),
        rotation.normalize(),
        Vec3::from_array(translation),
      ))
    },
  }
}

fn pose(point: Mat4, index: usize) -> Result<Pose, AssetError> {
  let linear = Mat3::from_mat4(point);
  let determinant = linear.determinant();
  if determinant == 0.0 || !determinant.is_finite() {
    return Err(invalid(format!("Node {index} has a singular or non-finite mesh transform.")));
  }
  let normal = linear.inverse().transpose();
  if !normal.is_finite() {
    return Err(invalid(format!("Node {index} cannot transform normal vectors.")));
  }
  Ok(Pose { point, normal, mirror: determinant < 0.0 })
}

fn part(source: Primitive<'_>, pose: Pose) -> Result<Part<'_>, AssetError> {
  if source.mode() != Mode::Triangles {
    return Err(unsupported("The GLB must use triangle lists. Convert points, lines, strips, or fans to triangles."));
  }
  let position = source.get(&Semantic::Positions).ok_or_else(|| invalid("A mesh primitive has no positions."))?;
  expect_float(&position, Dimensions::Vec3, "POSITION")?;
  let source_vertices = position.count();
  let mut normals = false;
  let mut tangents = false;
  let mut uv = false;
  for (semantic, accessor) in source.attributes() {
    check_count(accessor.count(), source_vertices, "vertex attribute")?;
    if let Some(view) = accessor.view()
      && (!accessor.offset().is_multiple_of(4) || !view.stride().unwrap_or(accessor.size()).is_multiple_of(4))
    {
      return Err(invalid(format!("Vertex accessor {} must align elements to four bytes.", accessor.index())));
    }
    match semantic {
      Semantic::Normals => {
        expect_float(&accessor, Dimensions::Vec3, "NORMAL")?;
        normals = true;
      },
      Semantic::Tangents => {
        expect_float(&accessor, Dimensions::Vec4, "TANGENT")?;
        tangents = true;
      },
      Semantic::TexCoords(0) => {
        let supported = match accessor.data_type() {
          DataType::U8 | DataType::U16 => accessor.normalized(),
          DataType::F32 => !accessor.normalized(),
          _ => false,
        };
        if accessor.dimensions() != Dimensions::Vec2 || !supported {
          return Err(invalid("TEXCOORD_0 must contain two floats or two normalized unsigned components."));
        }
        uv = true;
      },
      Semantic::Colors(_) => return Err(unsupported("Per-vertex colors are not supported.")),
      Semantic::Joints(_) | Semantic::Weights(_) => {
        return Err(unsupported("Skinned vertex attributes are not supported."));
      },
      _ => {},
    }
  }
  let indexed = source.indices();
  if let Some(indices) = &indexed
    && (indices.dimensions() != Dimensions::Scalar
      || indices.normalized()
      || !matches!(indices.data_type(), DataType::U8 | DataType::U16 | DataType::U32)
      || indices.view().is_some_and(|view| view.stride().is_some()))
  {
    return Err(invalid("Triangle indices must be tightly packed unsigned scalars."));
  }
  let corners = indexed.as_ref().map_or(source_vertices, Accessor::count);
  if corners == 0 || !corners.is_multiple_of(3) {
    return Err(invalid("A mesh primitive does not contain complete triangles."));
  }
  Ok(Part { source, uv, pose, source_vertices, corners, indexed: indexed.is_some(), normals, tangents })
}

fn expect_float(accessor: &Accessor<'_>, dimensions: Dimensions, semantic: &str) -> Result<(), AssetError> {
  if accessor.dimensions() != dimensions || accessor.data_type() != DataType::F32 || accessor.normalized() {
    return Err(invalid(format!("{semantic} has an invalid component type or element size.")));
  }
  Ok(())
}

fn check_count(actual: usize, expected: usize, name: &str) -> Result<(), AssetError> {
  if actual != expected {
    return Err(invalid(format!("Expected {expected} {name} values, found {actual}.")));
  }
  Ok(())
}

fn normalise(value: Vec3, name: &str) -> Result<Vec3, AssetError> {
  value
    .try_normalize()
    .ok_or_else(|| invalid(format!("A {name} vector is non-finite or has no length.")))
}

fn with_flat_normals(vertices: &[AssetVertex], indices: &[u32]) -> Vec<AssetVertex> {
  let mut flat = Vec::with_capacity(indices.len());
  for face in indices.as_chunks::<3>().0 {
    let a = vertices[face[0] as usize];
    let b = vertices[face[1] as usize];
    let c = vertices[face[2] as usize];
    let origin = Vec3::from_array(a.position);
    let normal = (Vec3::from_array(b.position) - origin)
      .cross(Vec3::from_array(c.position) - origin)
      .try_normalize()
      .unwrap_or(Vec3::Y)
      .to_array();
    flat.extend([a, b, c].into_iter().map(|vertex| AssetVertex { normal, ..vertex }));
  }
  flat
}

fn derive_tangents(vertices: &mut [AssetVertex], indices: &[u32], normal_map: bool) -> Result<(), AssetError> {
  if !normal_map {
    for vertex in vertices {
      let normal = Vec3::from_array(vertex.normal);
      vertex.tangent = normal.any_orthonormal_vector().extend(1.0).to_array();
    }
    return Ok(());
  }
  let mut directions = vec![(Vec3::ZERO, 0.0_f32); vertices.len()];
  for face in indices.as_chunks::<3>().0 {
    let a = vertices[face[0] as usize];
    let b = vertices[face[1] as usize];
    let c = vertices[face[2] as usize];
    let origin = Vec3::from_array(a.position);
    let x = Vec3::from_array(b.position) - origin;
    let y = Vec3::from_array(c.position) - origin;
    let uv_origin = Vec2::from_array(a.uv);
    let u = Vec2::from_array(b.uv) - uv_origin;
    let v = Vec2::from_array(c.uv) - uv_origin;
    let determinant = u.perp_dot(v);
    if determinant == 0.0 || !determinant.is_finite() {
      continue;
    }
    let direction = (v.y * x - u.y * y) * determinant.signum();
    let bitangent = (u.x * y - v.x * x) * determinant.signum();
    let (Some(direction), Some(bitangent)) = (direction.try_normalize(), bitangent.try_normalize()) else {
      continue;
    };
    for &index in face {
      let index = index as usize;
      let normal = Vec3::from_array(vertices[index].normal);
      let sign = normal.cross(direction).dot(bitangent).signum();
      let (sum, previous) = &mut directions[index];
      if *previous != 0.0 && *previous != sign {
        return Err(unsupported("A mirrored UV seam shares vertices. Split the seam or export vertex tangents."));
      }
      *sum += direction;
      *previous = sign;
    }
  }
  for (vertex, (direction, sign)) in vertices.iter_mut().zip(directions) {
    let normal = Vec3::from_array(vertex.normal);
    let tangent = (direction - normal * normal.dot(direction))
      .try_normalize()
      .unwrap_or_else(|| normal.any_orthonormal_vector());
    vertex.tangent = tangent.extend(if sign == 0.0 { 1.0 } else { sign }).to_array();
  }
  Ok(())
}
