mod asset;
mod camera;
mod project;
mod viewport;
mod web;

use std::f64::consts::FRAC_PI_2;

use artcraft_stage::{
  NodeKind, SceneCommand, SceneEditor, StageCamera, StageDocument, StageError, StageNode, StageTool, Transform,
  ViewportCamera,
};
use serde_json::{Value, json};

#[test]
fn native_scene_round_trip_keeps_ids_parent_links_and_world_transforms() {
  let mut parent = node("parent", None);
  parent.transform = Transform {
    position: [10.0, 20.0, 30.0],
    rotation: [0.0, 0.0, FRAC_PI_2],
    scale: [2.0, 1.0, 1.0],
  };
  let mut child = node("child", Some("parent"));
  child.transform = Transform {
    position: [1.0, 2.0, 3.0],
    rotation: [FRAC_PI_2, 0.0, 0.0],
    ..Transform::default()
  };
  let doc = StageDocument::from_parts(vec![child, parent], vec![camera("render")], Some("render".into())).unwrap();
  let point = [0.0, 1.0, 0.0];
  let world = doc.point_to_world("child", point).unwrap();
  assert_close(world, [8.0, 22.0, 34.0]);

  let loaded = StageDocument::from_json(&doc.to_json().unwrap()).unwrap();
  assert!(loaded.node("parent").is_some());
  assert_eq!(loaded.node("child").unwrap().maybe_parent.as_deref(), Some("parent"));
  assert_eq!(loaded.render_camera().unwrap().id, "render");
  assert_close(loaded.point_to_world("child", point).unwrap(), world);
}

#[test]
fn deserializing_a_cyclic_graph_or_future_native_version_fails() {
  let doc = StageDocument::from_parts(vec![node("a", None), node("b", Some("a"))], vec![], None).unwrap();
  let mut value = serde_json::to_value(&doc).unwrap();
  value["nodes"][0]["maybe_parent"] = json!("b");
  let error = serde_json::from_value::<StageDocument>(value).unwrap_err();
  assert!(error.to_string().contains("cycle"));

  let mut value = serde_json::to_value(&doc).unwrap();
  value["version"] = json!(doc.version() + 1);
  let error = serde_json::from_value::<StageDocument>(value).unwrap_err();
  assert!(error.to_string().contains("unsupported"));
}

#[test]
fn graph_boundary_rejects_missing_parents_and_duplicate_ids() {
  let missing = StageDocument::from_parts(vec![node("a", Some("missing"))], vec![], None);
  assert!(matches!(missing, Err(StageError::MissingParent { id, parent }) if id == "a" && parent == "missing"));
  let duplicate = StageDocument::from_parts(vec![node("a", None), node("a", None)], vec![], None);
  assert!(matches!(duplicate, Err(StageError::DuplicateNode(id)) if id == "a"));
}

#[test]
fn a_deep_child_first_graph_uses_the_same_transform_path_as_a_shallow_graph() {
  let length = 8_192u32;
  let nodes = (0..length)
    .rev()
    .map(|index| {
      let maybe_parent = index.checked_sub(1).map(|parent| parent.to_string());
      let mut node = node(&index.to_string(), maybe_parent.as_deref());
      node.transform.position[0] = 1.0;
      node
    })
    .collect();
  let doc = StageDocument::from_parts(nodes, vec![], None).unwrap();
  let world = doc.point_to_world(&(length - 1).to_string(), [0.0; 3]).unwrap();
  assert_close(world, [f64::from(length), 0.0, 0.0]);
}

#[test]
fn a_transform_gesture_has_one_undo_step_and_never_saves_its_preview() {
  let mut editor = editor();
  editor.set_selection(Some("a".into())).unwrap();
  editor.set_tool(StageTool::Translate);
  editor
    .set_viewport_camera(ViewportCamera {
      position: [0.0, 4.0, 6.0],
      rotation: [0.1, 0.0, 0.0],
    })
    .unwrap();
  let before = editor.document().to_json().unwrap();
  let initial = editor.document().node("a").unwrap().transform;

  editor.begin_transform("a").unwrap();
  for offset in [0.03, 0.17, 0.28, 0.91] {
    editor
      .preview_transform(Transform {
        position: [offset, 0.0, 0.0],
        ..initial
      })
      .unwrap();
  }
  let end = editor.session().maybe_drag_preview.as_ref().unwrap().transform;
  assert_eq!(editor.document().to_json().unwrap(), before);
  assert!(!editor.can_undo());
  assert!(editor.commit_transform().unwrap());
  assert!(editor.session().maybe_drag_preview.is_none());
  assert_close(editor.document().node("a").unwrap().transform.position, end.position);

  assert!(editor.undo().unwrap());
  assert_eq!(editor.document().to_json().unwrap(), before);
  assert!(!editor.undo().unwrap());
  assert!(editor.redo().unwrap());
  assert_close(editor.document().node("a").unwrap().transform.position, end.position);
}

#[test]
fn invalid_commands_cancelled_gestures_and_no_ops_preserve_redo() {
  let mut editor = editor();
  let before = editor.document().node("a").unwrap().transform;
  let next = Transform {
    position: [3.0, 2.0, 1.0],
    ..before
  };
  editor
    .execute(SceneCommand::SetTransform {
      id: "a".into(),
      transform: next,
    })
    .unwrap();
  assert!(editor.undo().unwrap());

  editor.begin_transform("a").unwrap();
  editor.preview_transform(next).unwrap();
  let broken = Transform {
    scale: [1.0, f64::NAN, 1.0],
    ..next
  };
  assert!(matches!(editor.preview_transform(broken), Err(StageError::NonFiniteTransform(id)) if id == "a"));
  assert_eq!(editor.session().maybe_drag_preview.as_ref().unwrap().transform, next);
  assert!(matches!(editor.undo(), Err(StageError::GestureActive)));
  assert!(editor.cancel_transform());

  let mut cyclic = editor.document().node("a").unwrap().clone();
  cyclic.maybe_parent = Some("b".into());
  assert!(matches!(editor.execute(SceneCommand::ReplaceNode(cyclic)), Err(StageError::ParentCycle(id)) if id == "a"));
  assert!(
    matches!(editor.execute(SceneCommand::SetTransform { id: "a".into(), transform: broken }),
    Err(StageError::NonFiniteTransform(id)) if id == "a")
  );
  assert!(
    !editor
      .execute(SceneCommand::SetTransform {
        id: "a".into(),
        transform: before
      })
      .unwrap()
  );
  assert!(editor.can_redo());
  assert!(editor.redo().unwrap());
  assert_close(editor.document().node("a").unwrap().transform.position, next.position);
}

#[test]
fn locked_nodes_can_be_hidden_or_unlocked_and_history_preserves_identity() {
  let mut editor = editor();
  let mut child = editor.document().node("b").unwrap().clone();
  child.locked = true;
  editor.execute(SceneCommand::ReplaceNode(child.clone())).unwrap();
  assert!(matches!(editor.begin_transform("b"), Err(StageError::Locked(id)) if id == "b"));
  child.visible = false;
  editor.execute(SceneCommand::ReplaceNode(child.clone())).unwrap();
  child.locked = false;
  editor.execute(SceneCommand::ReplaceNode(child)).unwrap();
  editor.set_selection(Some("b".into())).unwrap();
  assert!(
    matches!(editor.execute(SceneCommand::RemoveNode { id: "a".into() }), Err(StageError::HasChildren(id)) if id == "a")
  );
  editor.execute(SceneCommand::RemoveNode { id: "b".into() }).unwrap();
  assert!(editor.session().maybe_selected_node.is_none());
  assert!(editor.undo().unwrap());
  let restored = editor.document().node("b").unwrap();
  assert_eq!(restored.maybe_parent.as_deref(), Some("a"));
  assert!(!restored.visible && !restored.locked);
}

#[test]
fn render_camera_edits_are_undoable_and_never_leave_a_missing_camera() {
  let mut editor = editor();
  assert!(
    matches!(editor.execute(SceneCommand::SetRenderCamera { maybe_id: Some("missing".into()) }),
    Err(StageError::UnknownCamera(id)) if id == "missing")
  );
  editor.execute(SceneCommand::SetCamera(camera("preview"))).unwrap();
  editor
    .execute(SceneCommand::SetRenderCamera {
      maybe_id: Some("preview".into()),
    })
    .unwrap();
  assert!(
    matches!(editor.execute(SceneCommand::RemoveCamera { id: "preview".into() }),
    Err(StageError::RenderCameraInUse(id)) if id == "preview")
  );
  assert!(editor.undo().unwrap());
  assert!(editor.document().render_camera().is_none());
  assert!(editor.undo().unwrap());
  assert!(editor.document().cameras().is_empty());
  assert!(editor.redo().unwrap());
  assert!(editor.redo().unwrap());
  assert_eq!(editor.document().render_camera().unwrap().id, "preview");
}

#[test]
fn deserialized_commands_respect_document_invariants() {
  let mut editor = editor();
  let command = SceneCommand::ReplaceNode(node("a", Some("b")));
  let value: Value = serde_json::to_value(command).unwrap();
  let parsed: SceneCommand = serde_json::from_value(value).unwrap();
  assert!(matches!(editor.execute(parsed), Err(StageError::ParentCycle(_))));
  assert!(!editor.can_undo());
}

fn node(id: &str, maybe_parent: Option<&str>) -> StageNode {
  let mut node = StageNode::new(id, id, NodeKind::Group);
  node.maybe_parent = maybe_parent.map(str::to_owned);
  node
}

fn camera(id: &str) -> StageCamera {
  StageCamera {
    id: id.into(),
    name: "Test camera".into(),
    transform: Transform::default(),
    maybe_focal_length_mm: Some(35.0),
    maybe_look_at: None,
    maybe_output: None,
  }
}

fn editor() -> SceneEditor {
  let doc = StageDocument::from_parts(vec![node("a", None), node("b", Some("a"))], vec![], None).unwrap();
  SceneEditor::new(doc)
}

fn assert_close(actual: [f64; 3], expected: [f64; 3]) {
  for (actual, expected) in actual.into_iter().zip(expected) {
    assert!((actual - expected).abs() < 1e-9, "{actual} versus {expected}");
  }
}
