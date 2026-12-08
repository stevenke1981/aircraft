use artcraft_stage::project;
use artcraft_stage::viewport::{Axis, Gizmo, Space, ViewportRect, render_camera_frustum, render_camera_projection, world_pose};
use artcraft_stage::{
  CameraOutput, NodeKind, SceneCommand, SceneEditor, StageCamera, StageDocument, StageError, StageNode, StageTool,
  Transform, ViewportCamera,
};
use glam::{Vec2, Vec3};
use serde_json::json;

#[test]
fn camera_edits_round_trip_through_a_saved_project_and_one_undo_step() {
  let initial = camera("shot");
  let document = scene(Some(initial.clone()));
  let legacy_json = document.to_json().unwrap();
  assert!(!legacy_json.contains("maybe_output"));
  let legacy = StageDocument::from_json(&legacy_json).unwrap();
  assert_eq!(legacy.render_camera().unwrap().output(), CameraOutput::default());
  assert_eq!(legacy.render_camera().unwrap().focal_length_mm(), 35.0);

  let mut editor = SceneEditor::new(document);
  editor.set_selection(Some("subject".into())).unwrap();
  let viewport = ViewportCamera { position: [1.0, 3.0, 6.0], rotation: [0.1, 0.2, 0.0] };
  editor.set_viewport_camera(viewport).unwrap();
  let session = editor.session().clone();
  let mut changed = initial.clone();
  changed.transform.position = [2.0, 1.0, 7.0];
  changed.transform.rotation = [-0.22, 0.41, -0.18];
  changed.maybe_focal_length_mm = Some(52.5);
  changed.maybe_output = Some(CameraOutput::new(731, 447).unwrap());
  assert!(editor.execute(SceneCommand::SetCamera(changed.clone())).unwrap());
  assert_eq!(editor.session(), &session);

  let folder = tempfile::tempdir().unwrap();
  let path = folder.path().join("shot.stage.json");
  project::save(&path, editor.document(), None).unwrap();
  let reopened = project::open(&path).unwrap();
  assert_eq!(&reopened, editor.document());
  assert_eq!(reopened.render_camera(), Some(&changed));
  assert!(editor.undo().unwrap());
  assert_eq!(editor.document().render_camera(), Some(&initial));
  assert!(!editor.undo().unwrap());
  assert!(editor.redo().unwrap());
  assert_eq!(editor.document().render_camera(), Some(&changed));
  assert_eq!(editor.session(), &session);
}

#[test]
fn capture_limits_apply_when_reading_documents_and_executing_camera_commands() {
  let edge = CameraOutput::MAX_EDGE;
  let other = (CameraOutput::MAX_PIXELS / u64::from(edge)) as u32;
  let bound = CameraOutput::new(edge, other).unwrap();
  assert!(bound.aspect() > 1.0);
  assert!(CameraOutput::new(other, edge).unwrap().aspect() < 1.0);
  for (width, height) in [(0, other), (edge, 0), (edge + 1, 1), (edge, other + 1), (u32::MAX, u32::MAX)] {
    assert!(matches!(CameraOutput::new(width, height), Err(StageError::InvalidCameraOutput { .. })));
  }

  let initial = camera("shot");
  let document = scene(Some(initial.clone()));
  let mut json = serde_json::to_value(&document).unwrap();
  json["cameras"][0]["maybe_output"] = json!({"width": edge, "height": other + 1});
  let error = StageDocument::from_json(&json.to_string()).unwrap_err();
  assert!(error.to_string().contains("capture limits"));
  let mut editor = SceneEditor::new(document);
  let broken = StageCamera { maybe_output: Some(CameraOutput { width: edge, height: other + 1 }), ..initial.clone() };
  assert!(matches!(editor.execute(SceneCommand::SetCamera(broken)), Err(StageError::InvalidCameraOutput { .. })));
  assert_eq!(editor.document().render_camera(), Some(&initial));
  assert!(!editor.can_undo());
}

#[test]
fn creating_a_render_camera_inserts_and_assigns_it_in_one_edit() {
  for prior in [None, Some(camera("old"))] {
    let document = scene(prior.clone());
    let mut editor = SceneEditor::new(document.clone());
    let new = camera("new");
    assert!(editor.execute(SceneCommand::CreateRenderCamera(new.clone())).unwrap());
    assert_eq!(editor.document().render_camera(), Some(&new));
    assert_eq!(editor.document().cameras().len(), document.cameras().len() + 1);
    assert!(
      matches!(editor.execute(SceneCommand::CreateRenderCamera(new.clone())), Err(StageError::DuplicateCamera(id)) if id == new.id)
    );
    assert!(editor.undo().unwrap());
    assert_eq!(editor.document(), &document);
    assert!(!editor.can_undo());
    assert!(editor.redo().unwrap());
    assert_eq!(editor.document().render_camera(), Some(&new));
  }
}

#[test]
fn frustum_corners_land_on_the_fitted_render_frame_and_match_the_pose() {
  let mut camera = camera("shot");
  camera.transform = Transform { position: [1.4, 2.2, 5.8], rotation: [-0.48, 0.33, -0.27], scale: [2.0, 0.6, -1.0] };
  camera.maybe_look_at = Some([12.0, -4.0, 0.0]);
  camera.maybe_focal_length_mm = Some(60.0);

  let mut reference = StageNode::new("rig", "Rig", NodeKind::Group);
  reference.transform = Transform { scale: [1.0; 3], ..camera.transform };
  let reference = StageDocument::from_parts(vec![reference], vec![], None).unwrap();
  let in_world = |point| Vec3::from_array(reference.point_to_world("rig", point).unwrap().map(|value| value as f32));

  for (width, height) in [(731, 447), (447, 731)] {
    camera.maybe_output = Some(CameraOutput::new(width, height).unwrap());
    let rect = rect(1.5);
    let projection = render_camera_projection(&camera, rect).unwrap();
    let frame = projection.rect;
    assert_eq!(frame.scale, rect.scale);
    assert!((frame.size.x / frame.size.y - camera.output().aspect()).abs() < 1e-5);
    assert!(frame.size.cmple(rect.size + Vec2::splat(1e-4)).all());
    assert!((frame.origin + frame.size * 0.5).distance(rect.origin + rect.size * 0.5) < 1e-3);
    assert!(projection.ray(rect.origin + Vec2::ONE).is_none());

    let distance = 3.25;
    let frustum = render_camera_frustum(&camera, distance).unwrap();
    let half_height = f64::from(distance) * 12.0 / camera.focal_length_mm();
    let half_width = half_height * f64::from(width) / f64::from(height);
    let corners = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)];
    for (index, (u, v)) in corners.into_iter().enumerate() {
      let [eye, corner] = frustum[index];
      assert!(eye.distance(projection.eye) < 1e-4);
      let expected_world = in_world([(2.0 * u - 1.0) * half_width, (1.0 - 2.0 * v) * half_height, -f64::from(distance)]);
      assert!(corner.distance(expected_world) < 1e-4);
      let projected = projection.point(corner).unwrap();
      let expected_pixel = frame.origin + frame.size * Vec2::new(u as f32, v as f32);
      assert!(projected.distance(expected_pixel) < 1e-3, "{projected:?} versus {expected_pixel:?}");
      assert_eq!(frustum[index + 4], [corner, frustum[(index + 1) % 4][1]]);
    }
    let center = frame.origin + frame.size * 0.5;
    let ray = projection.ray_physical(center * frame.scale).unwrap();
    let forward = (in_world([0.0, 0.0, -1.0]) - projection.eye).normalize();
    assert!(ray.direction.distance(forward) < 1e-4);
  }
}

#[test]
fn lens_controls_magnify_the_scene_with_a_stable_gizmo_screen_size() {
  let camera = camera("shot");
  let wider = render_camera_projection(&camera, rect(1.0)).unwrap();
  let longer_camera = StageCamera { maybe_focal_length_mm: Some(2.0 * camera.focal_length_mm()), ..camera };
  let longer = render_camera_projection(&longer_camera, rect(1.0)).unwrap();
  let distance_to_center = |projection: artcraft_stage::viewport::Projection| {
    projection.point(Vec3::X).unwrap().distance(projection.point(Vec3::ZERO).unwrap())
  };
  assert!((distance_to_center(longer) / distance_to_center(wider) - 2.0).abs() < 1e-4);

  let document = scene(None);
  let pose = world_pose(&document, "subject", None).unwrap();
  let handle = |projection| {
    let gizmo = Gizmo::new(pose, projection, StageTool::Translate, Space::World).unwrap();
    let segment = gizmo.segments.iter().find(|segment| segment.axis == Axis::X).unwrap();
    segment.start.distance(segment.end)
  };
  assert!((handle(longer) - handle(wider)).abs() < 1e-3);
}

fn scene(maybe_camera: Option<StageCamera>) -> StageDocument {
  let subject = StageNode::new("subject", "Subject", NodeKind::Group);
  let id = maybe_camera.as_ref().map(|camera| camera.id.clone());
  StageDocument::from_parts(vec![subject], maybe_camera.into_iter().collect(), id).unwrap()
}

fn camera(id: &str) -> StageCamera {
  StageCamera {
    id: id.into(),
    name: "Render camera".into(),
    transform: Transform { position: [0.0, 0.0, 6.0], ..Transform::default() },
    maybe_output: None,
    maybe_focal_length_mm: None,
    maybe_look_at: None,
  }
}

fn rect(scale: f32) -> ViewportRect {
  ViewportRect { origin: Vec2::new(51.0, 72.0), size: Vec2::new(670.0, 488.0), scale }
}
