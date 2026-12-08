use super::*;

#[test]
fn capture_freezes_committed_geometry_and_optics_without_editing_the_session() {
  let mut stage = Stage::new().unwrap();
  stage.activate(StageAction::Add(PrimitiveKind::Cylinder));
  stage.activate(StageAction::Add(PrimitiveKind::Box));
  stage.activate(StageAction::Undo);
  assert!(stage.editor.can_undo() && stage.editor.can_redo());

  let node = stage.editor.document().node("box").unwrap();
  let committed = world_pose(stage.editor.document(), &node.id, None).unwrap();
  let mut changed = node.transform;
  changed.position[0] += 4.0;
  stage.editor.begin_transform("box").unwrap();
  stage.editor.preview_transform(changed).unwrap();
  let document = stage.editor.document().clone();
  let session = stage.editor.session().clone();
  let viewport = stage.camera.session_camera();
  let revision = stage.revision;

  let frozen = stage.capture_input().unwrap();
  assert_eq!(stage.editor.document(), &document);
  assert_eq!(stage.editor.session(), &session);
  assert_eq!(stage.camera.session_camera(), viewport);
  assert_eq!(stage.revision, revision);
  assert!(stage.editor.can_undo() && stage.editor.can_redo());
  assert!(frozen.overlays.is_empty());
  assert!(frozen.objects.iter().all(|object| !object.selected));
  assert_eq!(frozen.objects[0].matrix, committed.matrix.to_cols_array_2d());

  stage.editor.commit_transform().unwrap();
  assert!(stage.set_number(NumberField::Camera(CameraField::FocalLength), "75"));
  let after = stage.capture_input().unwrap();
  assert_ne!(after.objects[0].matrix, frozen.objects[0].matrix);
  assert_ne!(after.view_projection, frozen.view_projection);
  assert_eq!(frozen.objects[0].matrix, committed.matrix.to_cols_array_2d());
}
