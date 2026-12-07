use std::fs::File;
use std::path::Path;

use artcraft_stage::project::{self, ProjectError};
use artcraft_stage::{AssetReference, MaterialColor, NodeKind, StageDocument, StageNode, Transform};

#[test]
fn stage_project_restores_material_pose_reference_and_identity() {
  let directory = tempfile::tempdir().unwrap();
  let path = directory.path().join("workbench.stage.json");
  let document = scene();
  project::save(&path, &document, Some(directory.path())).unwrap();
  let reopened = project::open(&path).unwrap();
  assert_eq!(reopened, document);
  assert_eq!(
    reopened.point_to_world("module-1", [1.0, 0.0, 0.0]).unwrap(),
    document.point_to_world("module-1", [1.0, 0.0, 0.0]).unwrap()
  );
}

#[test]
fn save_as_keeps_the_original_geometry_reference() {
  let original = tempfile::tempdir().unwrap();
  let destination = tempfile::tempdir().unwrap();
  let path = destination.path().join("another.stage.json");
  let document = scene();
  project::save(&path, &document, Some(original.path())).unwrap();
  let reopened = project::open(&path).unwrap();
  let node = reopened.node("module-1").unwrap();
  let NodeKind::Asset {
    reference: AssetReference::LocalPath(reference),
  } = &node.kind
  else {
    panic!("Expected the local geometry reference")
  };
  assert_eq!(Path::new(reference), original.path().join("module.glb"));
  assert_eq!(node.material, document.node("module-1").unwrap().material);
}

#[test]
fn a_large_invalid_project_cannot_replace_or_reopen_a_valid_one() {
  let directory = tempfile::tempdir().unwrap();
  let project_path = directory.path().join("good.stage.json");
  let bad_path = directory.path().join("huge.stage.json");
  let good = scene();
  project::save(&project_path, &good, None).unwrap();
  File::create(&bad_path).unwrap().set_len(9 * 1024 * 1024).unwrap();
  assert!(matches!(project::open(&bad_path), Err(ProjectError::TooLarge)));

  let mut excessive = good.node("module-1").unwrap().clone();
  excessive.name = "x".repeat(9 * 1024 * 1024);
  let excessive = StageDocument::from_parts(vec![excessive], vec![], None).unwrap();
  assert!(matches!(
    project::save(&project_path, &excessive, None),
    Err(ProjectError::TooLarge)
  ));
  assert_eq!(project::open(&project_path).unwrap(), good);
}

fn scene() -> StageDocument {
  let mut node = StageNode::new(
    "module-1",
    "Module",
    NodeKind::Asset {
      reference: AssetReference::LocalPath("module.glb".into()),
    },
  );
  node.transform = Transform {
    position: [-3.0, 1.25, 2.0],
    rotation: [0.25, -0.4, 0.3],
    scale: [1.0, 2.0, 0.5],
  };
  node.material.maybe_color = Some(MaterialColor::Rgb(0x1978af));
  node.material.maybe_metalness = Some(0.7);
  let library = StageNode::new(
    "library-model",
    "Library model",
    NodeKind::Asset {
      reference: AssetReference::MediaToken("mock-media-token".into()),
    },
  );
  StageDocument::from_parts(vec![node, library], vec![], None).unwrap()
}
