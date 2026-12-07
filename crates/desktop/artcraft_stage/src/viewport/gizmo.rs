use glam::{EulerRot, Quat, Vec2, Vec3};

use super::{Pose, Projection, rotation};
use crate::{StageTool, Transform};

const HANDLE_POINTS: f32 = 64.0;
const HIT_POINTS: f32 = 8.0;
const RING_SEGMENTS: usize = 48;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Axis {
  X,
  Y,
  Z,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Space {
  #[default]
  World,
  Local,
}

pub struct Gizmo {
  pub segments: Vec<HandleSegment>,
  center: Vec3,
  length: f32,
  pose: Pose,
  projection: Projection,
  tool: StageTool,
  space: Space,
}

/// Screen geometry shared by rendering and CPU handle hit testing.
#[derive(Clone, Copy, Debug)]
pub struct HandleSegment {
  pub start: Vec2,
  pub end: Vec2,
  pub axis: Axis,
}

pub struct GizmoDrag {
  initial: Transform,
  pose: Pose,
  projection: Projection,
  tool: StageTool,
  space: Space,
  axis: Axis,
  start: Vec2,
  mapping: DragMapping,
}

enum DragMapping {
  Line { direction: Vec2, units_per_point: f32 },
  Ring { center: Vec3, normal: Vec3, last: Vec3, total: f32 },
}

impl Axis {
  pub const ALL: [Self; 3] = [Self::X, Self::Y, Self::Z];

  pub fn index(self) -> usize {
    match self {
      Self::X => 0,
      Self::Y => 1,
      Self::Z => 2,
    }
  }

  pub fn vector(self) -> Vec3 {
    Vec3::AXES[self.index()]
  }
}

impl Gizmo {
  pub fn new(pose: Pose, projection: Projection, tool: StageTool, space: Space) -> Option<Self> {
    if !pose.can_transform() || tool == StageTool::Select {
      return None;
    }
    let center = pose.center();
    let length = projection.units_per_point(center) * HANDLE_POINTS;
    if length <= 0.0 || projection.point(center).is_none() {
      return None;
    }
    let mut gizmo = Self { segments: Vec::new(), center, length, pose, projection, tool, space };
    for axis in Axis::ALL {
      let direction = world_axis(pose, axis, space);
      if tool == StageTool::Rotate {
        gizmo.add_ring(axis, direction);
      } else {
        gizmo.add_segment(axis, center + direction * length * 0.17, center + direction * length);
      }
    }
    Some(gizmo)
  }

  pub fn pick(&self, point: Vec2) -> Option<Axis> {
    if !self.projection.rect.contains(point) {
      return None;
    }
    self.closest_segment(point).map(|segment| segment.axis)
  }

  pub fn drag(&self, point: Vec2, initial: Transform) -> Option<GizmoDrag> {
    let axis = self.pick(point)?;
    let mapping = if self.tool == StageTool::Rotate {
      let normal = world_axis(self.pose, axis, self.space);
      let ray = self.projection.ray(point)?;
      match ring_vector(self.projection, point, self.center, normal)
        .filter(|_| ray.direction.dot(normal).abs() > 0.15)
      {
        Some(last) => DragMapping::Ring { center: self.center, normal, last, total: 0.0 },
        None => {
          let segment = self.closest_segment(point)?;
          DragMapping::Line {
            direction: (segment.end - segment.start).try_normalize()?,
            units_per_point: 1.0 / HANDLE_POINTS,
          }
        },
      }
    } else {
      let center = self.projection.point(self.center)?;
      let tip = self.projection.point(self.center + world_axis(self.pose, axis, self.space) * self.length)?;
      let screen_axis = tip - center;
      let units = if self.tool == StageTool::Translate { self.length } else { 1.0 };
      DragMapping::Line {
        direction: screen_axis.try_normalize()?,
        units_per_point: units / screen_axis.length().max(10.0),
      }
    };
    Some(GizmoDrag {
      initial,
      pose: self.pose,
      projection: self.projection,
      tool: self.tool,
      space: self.space,
      axis,
      start: point,
      mapping,
    })
  }

  fn closest_segment(&self, point: Vec2) -> Option<&HandleSegment> {
    self
      .segments
      .iter()
      .filter_map(|segment| {
        let vector = segment.end - segment.start;
        let length = vector.length_squared();
        if length <= 0.001 {
          return None;
        }
        let t = ((point - segment.start).dot(vector) / length).clamp(0.0, 1.0);
        let distance = point.distance_squared(segment.start + vector * t);
        (distance <= HIT_POINTS * HIT_POINTS).then_some((distance, segment))
      })
      .min_by(|(left, _), (right, _)| left.total_cmp(right))
      .map(|(_, segment)| segment)
  }

  fn add_ring(&mut self, axis: Axis, normal: Vec3) {
    let (u, v) = normal.any_orthonormal_pair();
    let radius = self.length * 0.85;
    let point = |index| {
      let angle = std::f32::consts::TAU * index as f32 / RING_SEGMENTS as f32;
      self.center + radius * (angle.cos() * u + angle.sin() * v)
    };
    let points: Vec<_> = (0..=RING_SEGMENTS).map(point).collect();
    for pair in points.windows(2) {
      self.add_segment(axis, pair[0], pair[1]);
    }
  }

  fn add_segment(&mut self, axis: Axis, start: Vec3, end: Vec3) {
    if let (Some(start), Some(end)) = (self.projection.point(start), self.projection.point(end)) {
      self.segments.push(HandleSegment { start, end, axis });
    }
  }
}

impl GizmoDrag {
  pub fn axis(&self) -> Axis {
    self.axis
  }

  pub fn preview(&mut self, point: Vec2, snap: bool) -> Option<Transform> {
    let delta = match &mut self.mapping {
      DragMapping::Line { direction, units_per_point } => (point - self.start).dot(*direction) * *units_per_point,
      DragMapping::Ring { center, normal, last, total } => {
        let next = ring_vector(self.projection, point, *center, *normal)?;
        *total += normal.dot(last.cross(next)).atan2(last.dot(next));
        *last = next;
        *total
      },
    };
    transform_along_axis(self.initial, self.pose, self.tool, self.space, self.axis, delta, snap)
  }
}

/// Apply one translation (units), rotation (radians) or scale (additive factor).
/// A world-space scale projects the axis onto local TRS to avoid introducing shear.
pub fn transform_along_axis(
  mut transform: Transform,
  pose: Pose,
  tool: StageTool,
  space: Space,
  axis: Axis,
  delta: f32,
  snap: bool,
) -> Option<Transform> {
  if !pose.can_transform() || !delta.is_finite() {
    return None;
  }
  let step = match tool {
    StageTool::Select => return None,
    StageTool::Translate => 0.25,
    StageTool::Rotate => 15.0_f32.to_radians(),
    StageTool::Scale => 0.1,
  };
  let delta = if snap { (delta / step).round() * step } else { delta };
  if delta.abs() < 1e-6 {
    return Some(transform);
  }
  let direction = world_axis(pose, axis, space);
  match tool {
    StageTool::Translate => {
      let local = pose.parent_matrix.inverse().transform_vector3(direction * delta);
      if !local.is_finite() {
        return None;
      }
      for (component, offset) in transform.position.iter_mut().zip(local.to_array()) {
        *component += f64::from(offset);
      }
    },
    StageTool::Rotate => {
      let local_direction = pose.parent_rotation.conjugate() * direction;
      let rotated = Quat::from_axis_angle(local_direction.normalize(), delta) * rotation(transform);
      let (x, y, z) = rotated.to_euler(EulerRot::XYZ);
      transform.rotation = [x, y, z].map(f64::from);
    },
    StageTool::Scale => {
      let local = pose.rotation.conjugate() * direction;
      for (component, weight) in transform.scale.iter_mut().zip((local * local).to_array()) {
        *component += f64::from(weight * delta);
      }
    },
    StageTool::Select => return None,
  }
  Some(transform)
}

fn world_axis(pose: Pose, axis: Axis, space: Space) -> Vec3 {
  match space {
    Space::World => axis.vector(),
    Space::Local => pose.rotation * axis.vector(),
  }
}

fn ring_vector(projection: Projection, point: Vec2, center: Vec3, normal: Vec3) -> Option<Vec3> {
  let ray = projection.ray_unclipped(point)?;
  let denominator = ray.direction.dot(normal);
  if denominator.abs() < 1e-4 {
    return None;
  }
  let distance = (center - ray.origin).dot(normal) / denominator;
  (distance >= 0.0).then(|| (ray.origin + ray.direction * distance - center).try_normalize()).flatten()
}
