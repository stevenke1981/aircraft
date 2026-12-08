//! Generate an original Stage project with two different viewing compositions.

use std::env;
use std::error::Error;
use std::fs;
use std::path::PathBuf;

use artcraft_stage::project;
use artcraft_stage::{CameraOutput, MaterialColor, NodeKind, PrimitiveKind, StageCamera, StageDocument, StageNode, Transform};

fn main() -> Result<(), Box<dyn Error>> {
  let mut arguments = env::args_os().skip(1);
  let directory = arguments.next().map(PathBuf::from).ok_or("Supply a directory for the camera fixture")?;
  if arguments.next().is_some() {
    return Err("Supply exactly one output directory".into());
  }
  fs::create_dir_all(&directory)?;
  let cyan = subject(
    "cyan-box",
    "Cyan box",
    PrimitiveKind::Box,
    0x38bee5,
    Transform { position: [0.0, 0.82, 0.0], rotation: [-0.10, 0.28, 0.0], scale: [1.38, 1.45, 1.18] },
  );
  let amber = subject(
    "amber-sphere",
    "Amber sphere",
    PrimitiveKind::Sphere,
    0xffa235,
    Transform { position: [-2.67, 0.48, -0.18], scale: [0.84, 0.84, 0.84], ..Transform::default() },
  );
  let shot = StageCamera {
    id: "center-shot".into(),
    name: "Center shot".into(),
    transform: Transform { position: [0.0, 0.87, 6.0], ..Transform::default() },
    maybe_focal_length_mm: Some(63.0),
    maybe_look_at: None,
    maybe_output: Some(CameraOutput::new(731, 447)?),
  };
  let id = shot.id.clone();
  let document = StageDocument::from_parts(vec![cyan, amber], vec![shot], Some(id))?;
  project::save(&directory.join("distinct-cameras.stage.json"), &document, None)?;
  Ok(())
}

fn subject(id: &str, name: &str, shape: PrimitiveKind, color: u32, transform: Transform) -> StageNode {
  let mut node = StageNode::new(id, name, NodeKind::Primitive { shape });
  node.transform = transform;
  node.material.maybe_color = Some(MaterialColor::Rgb(color));
  node
}
