use artcraft_stage::web::{SaveIssue, WebSceneError, read_web_scene, write_web_scene};
use artcraft_stage::{AssetReference, CameraOutput, MaterialColor, NodeKind, PrimitiveKind, SceneCommand, SceneEditor, StageDocument};
use serde_json::{Value, json};

const CURRENT: &str = include_str!("../fixtures/save_manager_v2.json");
const LEGACY: &str = include_str!("../fixtures/save_manager_legacy.json");

#[test]
fn web_exports_report_new_native_camera_output_without_changing_original_json() {
  let source = json_value(CURRENT);
  let mut editor = SceneEditor::new(read_web_scene(CURRENT).unwrap());
  let mut camera = editor.document().render_camera().unwrap().clone();
  assert!(camera.maybe_output.is_none());
  camera.maybe_output = Some(CameraOutput::new(731, 447).unwrap());
  let name = camera.name.clone();
  let id = camera.id.clone();
  assert!(editor.execute(SceneCommand::SetCamera(camera)).unwrap());
  assert!(save_issues(editor.document()).iter().any(|issue| {
    issue.entry.contains(&name) && issue.entry.contains(&id) && issue.reason.contains("output dimensions")
  }));
  assert!(editor.undo().unwrap());
  assert_eq!(json_value(&write_web_scene(editor.document()).unwrap()), source);
}

#[test]
fn web_projection_and_round_trip_keep_scene_meaning() {
  let source = json_value(CURRENT);
  let document = read_web_scene(CURRENT).unwrap();

  let box_entry = scene_entry(&source, "Cube");
  let cube = document.node(entry_id(box_entry)).unwrap();
  assert_eq!(
    cube.kind,
    NodeKind::Primitive {
      shape: PrimitiveKind::Box
    }
  );
  assert_eq!(cube.name, box_entry["object_name"].as_str().unwrap());
  assert!(cube.maybe_parent.is_none());
  assert_eq!(
    cube.material.maybe_color,
    box_entry["color"]
      .as_str()
      .map(|color| MaterialColor::Text(color.into()))
  );
  assert_float_close(
    cube.material.maybe_metalness.unwrap(),
    box_entry["metalness"].as_f64().unwrap(),
  );

  let sphere = document.node(entry_id(scene_entry(&source, "Sphere"))).unwrap();
  assert!(!sphere.visible);
  let figure_entry = scene_entry(&source, "Workshop Figure");
  let figure = document.node(entry_id(figure_entry)).unwrap();
  let media_token = figure_entry["media_file_token"].as_str().unwrap();
  assert_eq!(
    figure.kind,
    NodeKind::Asset {
      reference: AssetReference::MediaToken(media_token.into())
    }
  );
  assert!(figure.locked);

  let opaque_entry = scene_entry(&source, "Fog Sample");
  let opaque = document.node(entry_id(opaque_entry)).unwrap();
  let NodeKind::Placeholder {
    source: preserved,
    reason,
  } = &opaque.kind
  else {
    panic!("the unsupported object needs an explicit placeholder");
  };
  assert_eq!(preserved, opaque_entry);
  assert!(!reason.trim().is_empty());

  let camera = document.render_camera().unwrap();
  let camera_source = source["cameras"]
    .as_array()
    .unwrap()
    .iter()
    .find(|camera| camera["id"] != "main")
    .unwrap();
  assert_eq!(camera.id, camera_source["id"].as_str().unwrap());
  assert_ne!(camera.id, source["selectedCameraId"].as_str().unwrap());
  assert!(document.cameras().iter().all(|camera| camera.id != "main"));
  assert_point_close(camera.transform.position, saved_xyz(&camera_source["position"]));
  assert_point_close(camera.maybe_look_at.unwrap(), saved_xyz(&camera_source["lookAt"]));
  assert_float_close(
    camera.maybe_focal_length_mm.unwrap(),
    camera_source["focalLength"].as_f64().unwrap(),
  );
  assert_eq!(document.skybox(), Some(&source["skybox"]));
  assert_eq!(document.timeline(), Some(&source["timeline"]));

  let native_reload = StageDocument::from_json(&document.to_json().unwrap()).unwrap();
  let written = write_web_scene(&native_reload).unwrap();
  assert_eq!(json_value(&written), source);
  let web_reload = read_web_scene(&written).unwrap();
  for reload in [&native_reload, &web_reload] {
    assert_eq!(reload.nodes().len(), document.nodes().len());
    for node in document.nodes() {
      let saved = reload.node(&node.id).unwrap();
      assert_eq!(saved.maybe_parent, node.maybe_parent);
      assert_point_close(
        reload.point_to_world(&node.id, [2.0, 1.0, -3.0]).unwrap(),
        document.point_to_world(&node.id, [2.0, 1.0, -3.0]).unwrap(),
      );
    }

    // The fixture's 90° X/Y angles act on a local point as Ry, then Rx,
    // after scaling. Using two nonzero angles distinguishes XYZ ordering.
    let [x, y, z] = saved_xyz(&box_entry["position"]);
    let [sx, sy, sz] = saved_xyz(&box_entry["scale"]);
    assert_point_close(
      reload.point_to_world(&cube.id, [2.0, 1.0, -3.0]).unwrap(),
      [x - 3.0 * sz, y + 2.0 * sx, z + sy],
    );
  }
}

#[test]
fn legacy_stubs_and_omissions_survive_round_trip() {
  let source = json_value(LEGACY);
  let document = read_web_scene(LEGACY).unwrap();
  let figure = document
    .node(entry_id(scene_entry(&source, "Old Workshop Figure")))
    .unwrap();
  assert!(figure.visible);
  assert!(document.render_camera().is_none());
  assert_eq!(json_value(&write_web_scene(&document).unwrap()), source);

  let box_entry = scene_entry(&source, "Box");
  let mut cube = document.node(entry_id(box_entry)).unwrap().clone();
  assert_eq!(
    cube.kind,
    NodeKind::Primitive {
      shape: PrimitiveKind::Box
    }
  );
  cube.name = "Restored block".into();
  let mut editor = SceneEditor::new(document);
  assert!(editor.execute(SceneCommand::ReplaceNode(cube)).unwrap());
  let issues = save_issues(editor.document());
  assert!(!named_issue(&issues, box_entry).reason.trim().is_empty());
}

#[test]
fn editing_a_primitive_preserves_other_web_data() {
  let mut source = json_value(CURRENT);
  let mut editor = SceneEditor::new(read_web_scene(CURRENT).unwrap());
  let cube = editor.document().node(entry_id(scene_entry(&source, "Cube"))).unwrap();
  let id = cube.id.clone();
  let mut transform = cube.transform;
  let before = editor.document().point_to_world(&id, [2.0, 1.0, -3.0]).unwrap();
  let distance = transform.scale[0];
  transform.position[0] += distance;
  assert!(
    editor
      .execute(SceneCommand::SetTransform {
        id: id.clone(),
        transform
      })
      .unwrap()
  );
  let mut moved = editor.document().node(&id).unwrap().clone();
  let new_name = "Blue workpiece";
  moved.name = new_name.into();
  assert!(editor.execute(SceneCommand::ReplaceNode(moved)).unwrap());

  let saved = write_web_scene(editor.document()).unwrap();
  let entries = source["scene"].as_array_mut().unwrap();
  let moved_entry = entries.iter_mut().find(|entry| entry_id(entry) == id).unwrap();
  moved_entry["position"]["x"] = json!(transform.position[0]);
  moved_entry["object_name"] = json!(new_name);
  assert_eq!(json_value(&saved), source);

  let reload = read_web_scene(&saved).unwrap();
  let renamed = reload.node(&id).unwrap();
  assert_eq!(renamed.name, new_name);
  assert_eq!(
    renamed.kind,
    NodeKind::Primitive {
      shape: PrimitiveKind::Box
    }
  );
  let after = reload.point_to_world(&id, [2.0, 1.0, -3.0]).unwrap();
  assert_point_close(after, [before[0] + distance, before[1], before[2]]);
}

#[test]
fn export_reports_opaque_and_timeline_deletions() {
  let source = json_value(CURRENT);
  let mut editor = SceneEditor::new(read_web_scene(CURRENT).unwrap());
  let opaque = scene_entry(&source, "Fog Sample");
  let animated = scene_entry(&source, "Sphere");
  for entry in [opaque, animated] {
    assert!(
      editor
        .execute(SceneCommand::RemoveNode {
          id: entry_id(entry).into()
        })
        .unwrap()
    );
  }

  let issues = save_issues(editor.document());
  assert!(named_issue(&issues, opaque).reason.contains("placeholder"));
  assert!(named_issue(&issues, animated).reason.contains("timeline"));
}

#[test]
fn export_reports_parent_links_that_the_web_format_cannot_save() {
  let source = json_value(CURRENT);
  let mut editor = SceneEditor::new(read_web_scene(CURRENT).unwrap());
  let box_entry = scene_entry(&source, "Cube");
  let mut cube = editor.document().node(entry_id(box_entry)).unwrap().clone();
  cube.maybe_parent = Some(entry_id(scene_entry(&source, "Sphere")).into());
  assert!(editor.execute(SceneCommand::ReplaceNode(cube)).unwrap());

  assert!(
    named_issue(&save_issues(editor.document()), box_entry)
      .reason
      .contains("parent")
  );
}

fn json_value(input: &str) -> Value {
  serde_json::from_str(input).unwrap()
}

fn scene_entry<'a>(document: &'a Value, name: &str) -> &'a Value {
  document["scene"]
    .as_array()
    .unwrap()
    .iter()
    .find(|entry| entry["object_name"] == name)
    .unwrap()
}

fn entry_id(entry: &Value) -> &str {
  entry["object_uuid"].as_str().unwrap()
}

fn saved_xyz(value: &Value) -> [f64; 3] {
  ["x", "y", "z"].map(|axis| value[axis].as_f64().unwrap())
}

fn assert_point_close(actual: [f64; 3], expected: [f64; 3]) {
  for (actual, expected) in actual.into_iter().zip(expected) {
    assert_float_close(actual, expected);
  }
}

fn assert_float_close(actual: f64, expected: f64) {
  let tolerance = 1e-10 * expected.abs().max(1.0);
  assert!(
    (actual - expected).abs() <= tolerance,
    "expected {expected}, got {actual}"
  );
}

fn save_issues(document: &StageDocument) -> Vec<SaveIssue> {
  match write_web_scene(document) {
    Err(WebSceneError::WouldLoseData(issues)) => issues,
    result => panic!("expected a loss report, got {result:?}"),
  }
}

fn named_issue<'a>(issues: &'a [SaveIssue], source: &Value) -> &'a SaveIssue {
  let name = source["object_name"].as_str().unwrap();
  let id = entry_id(source);
  issues
    .iter()
    .find(|issue| issue.entry.contains(name) && issue.entry.contains(id))
    .unwrap_or_else(|| panic!("expected a loss report naming {name} ({id}), got {issues:?}"))
}
