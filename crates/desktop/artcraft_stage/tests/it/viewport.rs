use artcraft_stage::viewport::{Axis, Gizmo, OrbitCamera, Ray, Space, ViewportRect, pick_node, world_pose};
use artcraft_stage::{NodeKind, PrimitiveKind, SceneEditor, StageDocument, StageTool};
use glam::{Vec2, Vec3};

use super::node;

#[test]
fn projected_handles_and_pointer_rays_agree_at_both_scales_in_a_minimum_window() {
  let doc = scene();
  let pose = world_pose(&doc, "near", None).unwrap();
  let camera = OrbitCamera::new(Vec3::ZERO, 0.55, 0.45, 6.0);
  for scale in [1.0, 1.5] {
    let rect = rect(scale);
    let projection = camera.project(rect).unwrap();
    let gizmo = Gizmo::new(pose, projection, StageTool::Translate, Space::World).unwrap();
    for segment in gizmo.segments.iter().filter(|segment| segment.axis != Axis::Z) {
      let physical = segment.end * scale;
      assert!(rect.contains(physical / scale));
      assert_eq!(gizmo.pick(physical / scale), Some(segment.axis));
    }
    let screen_center = projection.point(pose.center()).unwrap();
    let ray = projection.ray_physical(screen_center * scale).unwrap();
    assert_eq!(pick_node(&doc, ray).unwrap().id, "near");
    assert!(projection.ray_physical((rect.origin - Vec2::ONE) * scale).is_none());
  }
}

#[test]
fn hidden_bounds_do_not_occlude_and_locks_remove_handles() {
  let mut near = box_node("near", [0.0, 0.0, 1.0]);
  near.visible = false;
  let mut far = box_node("far", [0.0, 0.0, -1.0]);
  far.locked = true;
  let doc = StageDocument::from_parts(vec![far, near], vec![], None).unwrap();
  let rect = rect(1.0);
  let projection = OrbitCamera::new(Vec3::ZERO, 0.0, 0.0, 6.0).project(rect).unwrap();
  let ray = projection.ray(rect.origin + rect.size * 0.5).unwrap();
  assert_eq!(pick_node(&doc, ray).unwrap().id, "far");
  for id in ["near", "far"] {
    assert!(Gizmo::new(world_pose(&doc, id, None).unwrap(), projection, StageTool::Scale, Space::Local).is_none());
  }
  let mut editor = SceneEditor::new(doc);
  assert!(editor.begin_transform("far").is_err());
  assert!(!editor.can_undo());
}

#[test]
fn a_flattened_primitive_still_has_pickable_bounds() {
  let mut flat = box_node("flat", [0.0, 0.0, 0.0]);
  flat.transform.scale[2] = 0.0;
  let doc = StageDocument::from_parts(vec![flat], vec![], None).unwrap();
  let rect = rect(1.0);
  let projection = OrbitCamera::new(Vec3::ZERO, 0.0, 0.0, 6.0).project(rect).unwrap();
  let ray = projection.ray(rect.origin + rect.size * 0.5).unwrap();
  assert_eq!(pick_node(&doc, ray).unwrap().id, "flat");
}

#[test]
fn a_drop_ray_finds_a_curved_surface_above_the_ground() {
  let mut sphere = box_node("sphere", [0.0, 0.5, 0.0]);
  sphere.kind = NodeKind::Primitive {
    shape: PrimitiveKind::Sphere,
  };
  let doc = StageDocument::from_parts(vec![sphere], vec![], None).unwrap();
  let pose = world_pose(&doc, "sphere", None).unwrap();
  let ray = Ray {
    origin: Vec3::new(0.3, 4.0, 0.0),
    direction: -Vec3::Y,
  };
  let hit = ray.primitive_surface(pose, PrimitiveKind::Sphere).unwrap();
  let point = ray.point(hit);
  assert!((point.distance(pose.center()) - 0.5).abs() < 1e-5);
  assert!(hit < ray.ground_distance().unwrap());
  let miss = Ray {
    origin: ray.origin + Vec3::Z,
    ..ray
  };
  assert!(miss.primitive_surface(pose, PrimitiveKind::Sphere).is_none());
  assert!(miss.point(miss.ground_distance().unwrap()).y.abs() < 1e-5);
}

#[test]
fn projected_drag_previews_then_commits_once() {
  let mut editor = SceneEditor::new(scene());
  let initial = editor.document().node("near").unwrap().transform;
  let pose = world_pose(editor.document(), "near", None).unwrap();
  let projection = OrbitCamera::new(Vec3::ZERO, 0.55, 0.45, 6.0).project(rect(1.5)).unwrap();
  let gizmo = Gizmo::new(pose, projection, StageTool::Translate, Space::World).unwrap();
  let segment = gizmo.segments.iter().find(|segment| segment.axis == Axis::X).unwrap();
  let mut drag = gizmo.drag(segment.end, initial).unwrap();
  editor.begin_transform("near").unwrap();
  for fraction in [0.1, 0.5, 0.9] {
    let pointer = segment.end + (segment.end - segment.start) * fraction;
    editor.preview_transform(drag.preview(pointer, true).unwrap()).unwrap();
    assert!(!editor.can_undo());
  }
  assert!(editor.commit_transform().unwrap());
  let after = editor.document().node("near").unwrap().transform;
  assert!(after.position[0] > initial.position[0]);
  assert_eq!(after.position[1..], initial.position[1..]);
  assert!(editor.undo().unwrap());
  assert_eq!(editor.document().node("near").unwrap().transform, initial);
  assert!(!editor.can_undo());
  assert!(editor.redo().unwrap());
  assert_eq!(editor.document().node("near").unwrap().transform, after);
}

#[test]
fn viewport_matrix_matches_document_transform_with_a_parent() {
  let mut parent = box_node("parent", [2.0, -1.0, 3.0]);
  parent.transform.rotation = [0.6, 0.4, -0.7];
  parent.transform.scale = [2.0, 0.7, -1.0];
  let mut child = box_node("child", [0.5, 0.2, -1.0]);
  child.maybe_parent = Some(parent.id.clone());
  child.transform.rotation = [-0.3, 0.2, 0.8];
  let document = StageDocument::from_parts(vec![parent, child], vec![], None).unwrap();
  let point = Vec3::new(0.25, -0.3, 0.35);
  let expected = document.point_to_world("child", point.to_array().map(f64::from)).unwrap();
  let actual = world_pose(&document, "child", None).unwrap().matrix.transform_point3(point);
  assert!(actual.distance(Vec3::from_array(expected.map(|v| v as f32))) < 1e-5);
}

fn rect(scale: f32) -> ViewportRect {
  ViewportRect { origin: Vec2::new(216.0, 144.0), size: Vec2::new(480.0, 456.0), scale }
}

fn scene() -> StageDocument {
  StageDocument::from_parts(vec![box_node("far", [0.0, 0.0, -1.0]), box_node("near", [0.0, 0.0, 1.0])], vec![], None)
    .unwrap()
}

fn box_node(id: &str, position: [f64; 3]) -> artcraft_stage::StageNode {
  let mut node = node(id, None);
  node.kind = NodeKind::Primitive { shape: PrimitiveKind::Box };
  node.transform.position = position;
  node
}
