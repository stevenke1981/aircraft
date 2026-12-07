//! Viewport camera, projection and scene picking shared by native editing hosts.

mod gizmo;

use glam::{EulerRot, Mat4, Quat, Vec2, Vec3};

use crate::{DragPreview, NodeKind, PrimitiveKind, StageDocument, StageNode, Transform, ViewportCamera};

pub use gizmo::{Axis, Gizmo, GizmoDrag, HandleSegment, Space, transform_along_axis};

const FOV_Y: f32 = 45.0_f32.to_radians();
const NEAR: f32 = 0.025;
const FAR: f32 = 512.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewportRect {
  pub origin: Vec2,
  pub size: Vec2,
  pub scale: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct OrbitCamera {
  target: Vec3,
  yaw: f32,
  pitch: f32,
  distance: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct Projection {
  pub rect: ViewportRect,
  pub view_projection: Mat4,
  pub eye: Vec3,
  inverse: Mat4,
  forward: Vec3,
}

#[derive(Clone, Copy, Debug)]
pub struct Ray {
  pub origin: Vec3,
  pub direction: Vec3,
}

#[derive(Clone, Copy, Debug)]
pub struct Pose {
  pub matrix: Mat4,
  pub visible: bool,
  pub locked: bool,
  rotation: Quat,
  parent_matrix: Mat4,
  parent_rotation: Quat,
}

impl ViewportRect {
  pub fn contains(self, point: Vec2) -> bool {
    let local = point - self.origin;
    local.cmpge(Vec2::ZERO).all() && local.cmplt(self.size).all()
  }

  pub fn ndc(self, point: Vec2) -> Vec2 {
    let uv = (point - self.origin) / self.size;
    Vec2::new(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0)
  }

  fn logical_point(self, ndc: Vec2) -> Vec2 {
    self.origin + self.size * Vec2::new((ndc.x + 1.0) * 0.5, (1.0 - ndc.y) * 0.5)
  }
}

impl OrbitCamera {
  pub fn new(target: Vec3, yaw: f32, pitch: f32, distance: f32) -> Self {
    let mut camera = Self { target, yaw: 0.0, pitch: 0.0, distance: distance.clamp(0.1, FAR * 0.5) };
    camera.orbit(Vec2::new(-yaw, -pitch));
    camera
  }

  pub fn project(self, rect: ViewportRect) -> Option<Projection> {
    if !rect.origin.is_finite() || !rect.size.is_finite() || rect.size.min_element() <= 0.0 {
      return None;
    }
    let eye = self.eye();
    let forward = (self.target - eye).try_normalize()?;
    let view = Mat4::look_at_rh(eye, self.target, Vec3::Y);
    let perspective = Mat4::perspective_rh(FOV_Y, rect.size.x / rect.size.y, NEAR, FAR);
    let view_projection = perspective * view;
    let inverse = view_projection.inverse();
    inverse.is_finite().then_some(Projection { rect, view_projection, eye, inverse, forward })
  }

  pub fn orbit(&mut self, radians: Vec2) {
    self.yaw = (self.yaw - radians.x).rem_euclid(std::f32::consts::TAU);
    self.pitch = (self.pitch - radians.y).clamp(-1.55, 1.55);
  }

  pub fn pan(&mut self, points: Vec2, viewport_height: f32) {
    if viewport_height <= 0.0 {
      return;
    }
    let rotation = self.rotation();
    let units = 2.0 * self.distance * (FOV_Y * 0.5).tan() / viewport_height;
    self.target += rotation * Vec3::new(-points.x, points.y, 0.0) * units;
  }

  pub fn zoom(&mut self, steps: f32) {
    self.distance = (self.distance * (-steps * 0.12).exp()).clamp(0.1, FAR * 0.5);
  }

  pub fn frame(&mut self, center: Vec3, radius: f32, rect: ViewportRect) {
    let half_fov = (FOV_Y * 0.5).tan() * (rect.size.x / rect.size.y).min(1.0);
    self.target = center;
    self.distance = (radius.max(0.12) * 1.5 / half_fov).clamp(0.1, FAR * 0.5);
  }

  pub fn session_camera(self) -> ViewportCamera {
    let (x, y, z) = self.rotation().to_euler(EulerRot::XYZ);
    ViewportCamera { position: self.eye().to_array().map(f64::from), rotation: [x, y, z].map(f64::from) }
  }

  fn eye(self) -> Vec3 {
    self.target + self.rotation() * Vec3::Z * self.distance
  }

  fn rotation(self) -> Quat {
    Quat::from_rotation_y(self.yaw) * Quat::from_rotation_x(-self.pitch)
  }
}

impl Projection {
  pub fn point(self, world: Vec3) -> Option<Vec2> {
    let clip = self.view_projection * world.extend(1.0);
    if !clip.is_finite() || clip.w <= NEAR || clip.z > clip.w {
      return None;
    }
    Some(self.rect.logical_point(clip.truncate().truncate() / clip.w))
  }

  pub fn ray(self, point: Vec2) -> Option<Ray> {
    self.rect.contains(point).then(|| self.ray_unclipped(point)).flatten()
  }

  pub fn ray_physical(self, point: Vec2) -> Option<Ray> {
    if !self.rect.scale.is_finite() || self.rect.scale <= 0.0 {
      return None;
    }
    self.ray(point / self.rect.scale)
  }

  fn ray_unclipped(self, point: Vec2) -> Option<Ray> {
    let ndc = self.rect.ndc(point);
    let origin = self.inverse.project_point3(ndc.extend(0.0));
    let far = self.inverse.project_point3(ndc.extend(1.0));
    Some(Ray { origin, direction: (far - origin).try_normalize()? })
  }

  fn units_per_point(self, world: Vec3) -> f32 {
    2.0 * (world - self.eye).dot(self.forward) * (FOV_Y * 0.5).tan() / self.rect.size.y
  }
}

impl Ray {
  pub fn point(self, distance: f32) -> Vec3 {
    self.origin + self.direction * distance
  }

  pub fn in_model(self, model: Mat4) -> Option<Self> {
    let inverse = model.inverse();
    inverse.is_finite().then(|| Self {
      origin: inverse.transform_point3(self.origin),
      direction: inverse.transform_vector3(self.direction),
    })
  }

  pub fn bounds_distance(self, pose: Pose, min: Vec3, max: Vec3) -> Option<f32> {
    let center = (min + max) * 0.5;
    let half = (max - min) * 0.5;
    if let Some(local) = self.in_model(pose.matrix) {
      return hit_bounds(
        Self {
          origin: local.origin - center,
          ..local
        },
        half,
      )
      .map(|(near, _)| near);
    }
    let half = pose.world_half_extent(half).max(Vec3::splat(0.002));
    let origin = self.origin - pose.matrix.transform_point3(center);
    hit_bounds(Self { origin, ..self }, half).map(|(near, _)| near)
  }

  pub fn ground_distance(self) -> Option<f32> {
    self.height_distance(0.0)
  }

  pub fn primitive_surface(self, pose: Pose, shape: PrimitiveKind) -> Option<f32> {
    let ray = self.in_model(pose.matrix)?;
    match shape {
      PrimitiveKind::Box => {
        let (near, far) = hit_bounds(ray, Vec3::splat(0.5))?;
        Some(if near > 0.0 { near } else { far })
      },
      PrimitiveKind::Sphere => positive_roots(ray.origin, ray.direction).next(),
      PrimitiveKind::Cylinder => {
        let radial = |value: Vec3| value.with_y(0.0);
        positive_roots(radial(ray.origin), radial(ray.direction))
          .filter(|&distance| ray.point(distance).y.abs() <= 0.5)
          .chain([-0.5, 0.5].into_iter().filter_map(|height| {
            let distance = ray.height_distance(height)?;
            (radial(ray.point(distance)).length_squared() <= 0.25).then_some(distance)
          }))
          .min_by(f32::total_cmp)
      },
      PrimitiveKind::Plane => {
        let distance = ray.ground_distance()?;
        let point = ray.point(distance);
        (point.x.abs() <= 0.5 && point.z.abs() <= 0.5).then_some(distance)
      },
      _ => None,
    }
  }

  /// Distance is measured along the original world ray if this ray was transformed to model space.
  pub fn triangle_distance(self, a: Vec3, b: Vec3, c: Vec3) -> Option<f32> {
    let (edge_ab, edge_ac) = (b - a, c - a);
    let p = self.direction.cross(edge_ac);
    let determinant = edge_ab.dot(p);
    if determinant.abs() <= 1e-8 {
      return None;
    }
    let offset = self.origin - a;
    let u = offset.dot(p) / determinant;
    let q = offset.cross(edge_ab);
    let v = self.direction.dot(q) / determinant;
    let distance = edge_ac.dot(q) / determinant;
    (u >= 0.0 && v >= 0.0 && u + v <= 1.0 && (0.0..=FAR).contains(&distance)).then_some(distance)
  }

  fn height_distance(self, height: f32) -> Option<f32> {
    let distance = (height - self.origin.y) / self.direction.y;
    (0.0..=FAR).contains(&distance).then_some(distance)
  }
}

impl Pose {
  pub fn center(self) -> Vec3 {
    self.matrix.w_axis.truncate()
  }

  pub fn can_transform(self) -> bool {
    self.visible && !self.locked
  }

  pub fn bounds_radius(self, shape: PrimitiveKind) -> Option<f32> {
    let half = primitive_half_extent(shape)?;
    // Sum the lengths for a conservative bound even under parent shear.
    Some(
      (self.matrix.x_axis.truncate() * half.x).length()
        + (self.matrix.y_axis.truncate() * half.y).length()
        + (self.matrix.z_axis.truncate() * half.z).length(),
    )
  }

  pub fn world_bounds(self, min: Vec3, max: Vec3) -> (Vec3, Vec3) {
    let center = self.matrix.transform_point3((min + max) * 0.5);
    let half = self.world_half_extent((max - min) * 0.5);
    (center - half, center + half)
  }

  fn world_half_extent(self, half: Vec3) -> Vec3 {
    self.matrix.x_axis.truncate().abs() * half.x
      + self.matrix.y_axis.truncate().abs() * half.y
      + self.matrix.z_axis.truncate().abs() * half.z
  }
}

/// Accumulate the native TRS transforms and effective visibility/lock to the root.
pub fn world_pose(document: &StageDocument, id: &str, maybe_preview: Option<&DragPreview>) -> Option<Pose> {
  let node = document.node(id)?;
  let transform = maybe_preview.filter(|preview| preview.node_id == id).map_or(node.transform, |p| p.transform);
  let mut parent_matrix = Mat4::IDENTITY;
  let mut parent_rotation = Quat::IDENTITY;
  let (mut visible, mut locked) = (node.visible, node.locked);
  let mut maybe_parent = node.maybe_parent.as_deref();
  while let Some(parent) = maybe_parent {
    let node = document.node(parent)?;
    let transform = maybe_preview.filter(|preview| preview.node_id == parent).map_or(node.transform, |p| p.transform);
    parent_matrix = matrix(transform) * parent_matrix;
    parent_rotation = rotation(transform) * parent_rotation;
    visible &= node.visible;
    locked |= node.locked;
    maybe_parent = node.maybe_parent.as_deref();
  }
  let matrix = parent_matrix * matrix(transform);
  matrix.is_finite().then_some(Pose {
    matrix,
    visible,
    locked,
    rotation: parent_rotation * rotation(transform),
    parent_matrix,
    parent_rotation,
  })
}

/// Find the nearest visible primitive bounds. Locked objects remain selectable for inspection.
pub fn pick_node(document: &StageDocument, ray: Ray) -> Option<&StageNode> {
  document
    .nodes()
    .iter()
    .filter_map(|node| {
      let NodeKind::Primitive { shape } = node.kind else {
        return None;
      };
      let half = primitive_half_extent(shape)?;
      let pose = world_pose(document, &node.id, None)?;
      if !pose.visible {
        return None;
      }
      let distance = ray.bounds_distance(pose, -half, half)?;
      Some((distance, node))
    })
    .min_by(|(left, _), (right, _)| left.total_cmp(right))
    .map(|(_, node)| node)
}

pub fn primitive_half_extent(shape: PrimitiveKind) -> Option<Vec3> {
  match shape {
    PrimitiveKind::Box | PrimitiveKind::Sphere | PrimitiveKind::Cylinder => Some(Vec3::splat(0.5)),
    PrimitiveKind::Plane => Some(Vec3::new(0.5, 0.002, 0.5)),
    _ => None,
  }
}

fn matrix(transform: Transform) -> Mat4 {
  Mat4::from_scale_rotation_translation(
    Vec3::from_array(transform.scale.map(|value| value as f32)),
    rotation(transform),
    Vec3::from_array(transform.position.map(|value| value as f32)),
  )
}

fn rotation(transform: Transform) -> Quat {
  let [x, y, z] = transform.rotation.map(|value| value as f32);
  Quat::from_euler(EulerRot::XYZ, x, y, z)
}

fn hit_bounds(ray: Ray, half: Vec3) -> Option<(f32, f32)> {
  let (mut near, mut far) = (0.0_f32, FAR);
  for axis in 0..3 {
    let origin = ray.origin[axis];
    let direction = ray.direction[axis];
    let edge = half[axis];
    if direction.abs() < f32::EPSILON {
      if origin.abs() > edge {
        return None;
      }
      continue;
    }
    let (a, b) = ((-edge - origin) / direction, (edge - origin) / direction);
    near = near.max(a.min(b));
    far = far.min(a.max(b));
    if near > far {
      return None;
    }
  }
  Some((near, far))
}

fn positive_roots(origin: Vec3, velocity: Vec3) -> impl Iterator<Item = f32> {
  let a = velocity.length_squared();
  let half_b = origin.dot(velocity);
  let discriminant = half_b * half_b - a * (origin.length_squared() - 0.25);
  let offset = discriminant.sqrt();
  [(-half_b - offset) / a, (-half_b + offset) / a]
    .into_iter()
    .filter(|root| (0.0..=FAR).contains(root))
}
