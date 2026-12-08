//! Viewport camera, projection and scene picking shared by native editing hosts.

mod gizmo;

use glam::{DQuat, EulerRot, Mat4, Quat, Vec2, Vec3};

use crate::{CameraOutput, DragPreview, NodeKind, PrimitiveKind, StageCamera, StageDocument, StageNode, Transform, ViewportCamera};

pub use gizmo::{Axis, Gizmo, GizmoDrag, HandleSegment, Space, transform_along_axis};

const ORBIT_FOV_Y: f32 = 45.0_f32.to_radians();
const RENDER_SENSOR_HEIGHT_MM: f64 = 24.0;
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
  tangent_half_fov: f32,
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

  fn is_valid(self) -> bool {
    self.origin.is_finite() && self.size.is_finite() && self.size.min_element() > 0.0
  }

  /// Fit a centered rectangle with the given positive finite aspect ratio.
  /// The caller provides a valid viewport and aspect ratio.
  pub fn fit_aspect(self, aspect: f32) -> Self {
    let height = self.size.y.min(self.size.x / aspect);
    let size = Vec2::new(height * aspect, height);
    Self { origin: self.origin + (self.size - size) * 0.5, size, ..self }
  }
}

impl OrbitCamera {
  pub fn new(target: Vec3, yaw: f32, pitch: f32, distance: f32) -> Self {
    let mut camera = Self { target, yaw: 0.0, pitch: 0.0, distance: distance.clamp(0.1, FAR * 0.5) };
    camera.orbit(Vec2::new(-yaw, -pitch));
    camera
  }

  pub fn project(self, rect: ViewportRect) -> Option<Projection> {
    let eye = self.eye();
    let forward = (self.target - eye).try_normalize()?;
    let view = Mat4::look_at_rh(eye, self.target, Vec3::Y);
    Projection::new(rect, view, eye, forward, rect.size.x / rect.size.y, ORBIT_FOV_Y)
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
    let units = 2.0 * self.distance * (ORBIT_FOV_Y * 0.5).tan() / viewport_height;
    self.target += rotation * Vec3::new(-points.x, points.y, 0.0) * units;
  }

  pub fn zoom(&mut self, steps: f32) {
    self.distance = (self.distance * (-steps * 0.12).exp()).clamp(0.1, FAR * 0.5);
  }

  pub fn frame(&mut self, center: Vec3, radius: f32, rect: ViewportRect) {
    let half_fov = (ORBIT_FOV_Y * 0.5).tan() * (rect.size.x / rect.size.y).min(1.0);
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

/// Fit the render camera's framing in a centered letterbox using its output aspect.
pub fn render_camera_projection(camera: &StageCamera, rect: ViewportRect) -> Option<Projection> {
  let (aspect, fov_y) = render_camera_lens(camera)?;
  let (eye, rotation) = render_camera_pose(camera)?;
  let view = Mat4::from_rotation_translation(rotation, eye).inverse();
  Projection::new(rect.fit_aspect(aspect), view, eye, rotation * Vec3::NEG_Z, aspect, fov_y)
}

/// Four spokes from the camera eye followed by four frame edges, starting at top left.
pub fn render_camera_frustum(camera: &StageCamera, distance: f32) -> Option<[[Vec3; 2]; 8]> {
  if !distance.is_finite() || distance <= 0.0 {
    return None;
  }
  let (aspect, fov_y) = render_camera_lens(camera)?;
  let (eye, rotation) = render_camera_pose(camera)?;
  let height = distance * (fov_y * 0.5).tan();
  let width = height * aspect;
  let points = [(-width, height), (width, height), (width, -height), (-width, -height)]
    .map(|(x, y)| eye + rotation * Vec3::new(x, y, -distance));
  if !points.iter().all(|point| point.is_finite()) {
    return None;
  }
  let [a, b, c, d] = points;
  Some([[eye, a], [eye, b], [eye, c], [eye, d], [a, b], [b, c], [c, d], [d, a]])
}

fn render_camera_lens(camera: &StageCamera) -> Option<(f32, f32)> {
  let output = camera.output();
  let aspect = CameraOutput::new(output.width, output.height).ok()?.aspect();
  let focal = camera.focal_length_mm();
  let fov_y = (2.0 * ((RENDER_SENSOR_HEIGHT_MM * 0.5) / focal).atan()) as f32;
  (fov_y > 0.0 && fov_y < std::f32::consts::PI).then_some((aspect, fov_y))
}

fn render_camera_pose(camera: &StageCamera) -> Option<(Vec3, Quat)> {
  let eye = Vec3::from_array(camera.transform.position.map(|value| value as f32));
  let [x, y, z] = camera.transform.rotation;
  if !eye.is_finite() || ![x, y, z].into_iter().all(f64::is_finite) {
    return None;
  }
  // Camera rotation is authoritative. Scale and the legacy look-at target
  // are retained in the document but do not change the optical frame.
  let orientation = DQuat::from_euler(EulerRot::XYZ, x, y, z).as_quat();
  Some((eye, orientation))
}

impl Projection {
  fn new(rect: ViewportRect, view: Mat4, eye: Vec3, forward: Vec3, aspect: f32, fov_y: f32) -> Option<Self> {
    if !rect.is_valid() || !aspect.is_finite() || aspect <= 0.0 {
      return None;
    }
    let view_projection = Mat4::perspective_rh(fov_y, aspect, NEAR, FAR) * view;
    let inverse = view_projection.inverse();
    let tangent_half_fov = (fov_y * 0.5).tan();
    inverse.is_finite().then_some(Self { rect, view_projection, eye, inverse, forward, tangent_half_fov })
  }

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
    2.0 * (world - self.eye).dot(self.forward) * self.tangent_half_fov / self.rect.size.y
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
