//! Render camera field editing and guide geometry for the viewport.

use artcraft_stage::viewport::{Axis, Projection, render_camera_frustum};
use artcraft_stage::{CameraOutput, StageCamera, Transform};
use glam::{Vec2, Vec3};

use super::gpu::OverlayVertex;
use super::{MAX_EDIT_MAGNITUDE, components, format_number};
use crate::theme as t;

const GUIDE_DISTANCE: f32 = 3.5;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum CameraField {
  Position(Axis),
  Rotation(Axis),
  FocalLength,
  Width,
  Height,
}

impl CameraField {
  pub(super) fn display(self, camera: &StageCamera) -> String {
    match self {
      Self::Position(axis) => format_number(camera.transform.position[axis.index()], 3),
      Self::Rotation(axis) => format_number(camera.transform.rotation[axis.index()].to_degrees(), 2),
      Self::FocalLength => format_number(camera.focal_length_mm(), 2),
      Self::Width => camera.output().width.to_string(),
      Self::Height => camera.output().height.to_string(),
    }
  }

  pub(super) fn set(self, camera: &mut StageCamera, text: &str) -> Result<(), String> {
    if matches!(self, Self::Width | Self::Height) {
      let value = text.parse::<u32>().map_err(|_| "Enter a whole number of output pixels.")?;
      let output = camera.output();
      let (width, height) = if self == Self::Width { (value, output.height) } else { (output.width, value) };
      camera.maybe_output = Some(CameraOutput::new(width, height).map_err(|error| error.to_string())?);
      return Ok(());
    }
    let value = text
      .parse::<f64>()
      .ok()
      .filter(|value| value.is_finite() && value.abs() <= MAX_EDIT_MAGNITUDE)
      .ok_or("Enter a camera value between −10,000 and 10,000.")?;
    match self {
      Self::Position(axis) => camera.transform.position[axis.index()] = value,
      Self::Rotation(axis) => camera.transform.rotation[axis.index()] = value.to_radians(),
      Self::FocalLength if value >= 0.1 => camera.maybe_focal_length_mm = Some(value),
      Self::FocalLength => return Err("Enter a focal length of at least 0.1 mm.".into()),
      Self::Width | Self::Height => {},
    }
    Ok(())
  }
}

pub(super) fn default_camera(id: String) -> StageCamera {
  StageCamera {
    id,
    name: "Render camera".into(),
    transform: Transform {
      position: [0.0, 2.3, 6.6],
      rotation: [-0.24, 0.0, 0.0],
      ..Transform::default()
    },
    maybe_focal_length_mm: None,
    maybe_look_at: None,
    maybe_output: None,
  }
}

pub(super) fn guides(camera: &StageCamera, projection: Projection) -> Vec<OverlayVertex> {
  let Some(segments) = render_camera_frustum(camera, GUIDE_DISTANCE) else { return Vec::new() };
  let color = components(t::STAGE_FRAMING_GUIDE);
  segments
    .into_iter()
    .filter_map(|[a, b]| clip_segment(projection, a, b))
    .filter_map(|[a, b]| {
      let side = (b - a).try_normalize()?.perp() * t::LINE_W;
      Some([a + side, a - side, b - side, a + side, b - side, b + side])
    })
    .flatten()
    .map(|point| OverlayVertex { position: projection.rect.ndc(point).to_array(), color })
    .collect()
}

fn clip_segment(projection: Projection, a: Vec3, b: Vec3) -> Option<[Vec2; 2]> {
  let clip_a = projection.view_projection * a.extend(1.0);
  let clip_b = projection.view_projection * b.extend(1.0);
  if !clip_a.is_finite() || !clip_b.is_finite() {
    return None;
  }
  // Clip in homogeneous space so a guide crossing the viewport edge or near plane still draws.
  let planes = |v: glam::Vec4| [v.x + v.w, v.w - v.x, v.y + v.w, v.w - v.y, v.z, v.w - v.z];
  let (mut first, mut last) = (0.0_f32, 1.0_f32);
  for (a, b) in planes(clip_a).into_iter().zip(planes(clip_b)) {
    if a < 0.0 && b < 0.0 {
      return None;
    }
    if a < 0.0 {
      first = first.max(a / (a - b));
    } else if b < 0.0 {
      last = last.min(a / (a - b));
    }
  }
  if first > last {
    return None;
  }
  Some([first, last].map(|t| {
    let p = clip_a.lerp(clip_b, t);
    let ndc = p.truncate().truncate() / p.w;
    projection.rect.origin + (ndc * Vec2::new(0.5, -0.5) + Vec2::splat(0.5)) * projection.rect.size
  }))
}
