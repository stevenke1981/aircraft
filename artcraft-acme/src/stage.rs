//! The Stage editing session and its native viewport.

mod assets;
mod camera;
mod capture;
mod capture_worker;
mod gpu;
mod project_io;
mod view;
mod worker;
#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use acme_core::{ImageKey, Logical, Point, Rect, Rgba8Image};
use acme_theme::ThemeColor;
use artcraft_stage::asset::DecodedAsset;
use artcraft_stage::viewport::{
  Axis, Gizmo, GizmoDrag, OrbitCamera, Pose, Projection, Ray, Space, ViewportRect, primitive_half_extent,
  render_camera_projection, transform_along_axis, world_pose,
};
use artcraft_stage::{
  AssetReference, CameraOutput, DragPreview, MaterialColor, NodeKind, PrimitiveKind, SceneCommand, SceneEditor, StageDocument, StageError,
  StageNode, StageTool, Transform, project,
};
use glam::{Vec2, Vec3};
use winit::keyboard::{Key, ModifiersState, NamedKey};

use self::assets::{Assets, Status as AssetStatus};
pub(crate) use self::camera::CameraField;
use self::capture::Capture;
use self::gpu::{AssetRenderIssue, OverlayVertex, RenderAsset, RenderInput, RenderObject, ViewportPalette};
use self::project_io::{Completed as ProjectCompleted, ProjectJob, Task as ProjectTask};
use self::worker::{Job, Stamp, Worker};
use crate::theme as t;
use crate::ui::Node;

const MAX_TEXTURE_EDGE: f32 = 1536.0;
pub(crate) const CAMERA_PREVIEW_LABEL: &str = "3D viewport · Render camera preview";
const MAX_EDIT_MAGNITUDE: f64 = 10_000.0;
const RENDER_POLL: Duration = Duration::from_millis(8);
const IMAGE_KEY: ImageKey = ImageKey::new(0x0800_0000_0000_0000);

pub(crate) struct Stage {
  editor: SceneEditor,
  assets: Assets,
  asset_directory: PathBuf,
  maybe_project_path: Option<PathBuf>,
  maybe_project_job: Option<ProjectJob>,
  maybe_project_error: Option<String>,
  maybe_open_started: Option<Instant>,
  frame_project_after_load: bool,
  gpu_asset_issues: Vec<AssetRenderIssue>,
  gpu_asset_issue_count: usize,
  camera: OrbitCamera,
  camera_inspector: bool,
  camera_view: bool,
  capture: Capture,
  space: Space,
  snap: bool,
  axis: Axis,
  outliner_page: usize,
  next_node: u64,
  maybe_notice: Option<String>,
  maybe_gesture: Option<Gesture>,
  maybe_rect: Option<ViewportRect>,
  revision: u64,
  maybe_worker: Option<Worker>,
  maybe_busy: Option<Stamp>,
  maybe_image: Option<(Stamp, Rgba8Image)>,
  maybe_render_error: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum StageAction {
  Viewport,
  ImportGlb,
  OpenProject,
  SaveProject,
  CameraSettings,
  ToggleCameraView,
  CapturePng,
  RetryCapture,
  CancelCapture,
  UploadCapture,
  RetryAsset(String),
  Add(PrimitiveKind),
  Select(String),
  Tool(StageTool),
  ToggleSpace,
  ToggleSnap,
  Frame,
  Undo,
  Redo,
  Delete,
  ToggleLock,
  ToggleVisibility,
  OutlinerPage(i8),
  Edit(NumberField),
  RetryViewport,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum StageDialog {
  Import,
  OpenProject,
  SaveProject,
  CapturePng,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum NumberField {
  Object(Field),
  Camera(CameraField),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Field {
  pub group: FieldGroup,
  pub axis: Axis,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum FieldGroup {
  Position,
  Rotation,
  Scale,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum StageButton {
  Select,
  Orbit,
  Pan,
}

enum Gesture {
  Camera { button: StageButton, last: Vec2 },
  Transform(Box<GizmoDrag>),
}

impl Stage {
  pub fn new() -> Result<Self, StageError> {
    let camera = OrbitCamera::new(Vec3::new(0.0, 0.42, 0.0), 0.65, 0.50, 7.1);
    let mut box_node = primitive("box", "Box", PrimitiveKind::Box, [-0.17, 0.65, 0.55]);
    box_node.transform.rotation[1] = 0.23;
    box_node.transform.scale = [1.15, 1.30, 1.15];
    let mut sphere = primitive("sphere", "Sphere", PrimitiveKind::Sphere, [-1.9, 0.63, 0.6]);
    sphere.transform.scale = [1.25; 3];
    let mut cylinder = primitive("cylinder", "Cylinder", PrimitiveKind::Cylinder, [1.33, 0.72, -0.37]);
    cylinder.transform.scale = [0.92, 1.44, 0.92];
    let mut plane = primitive("plane", "Plane", PrimitiveKind::Plane, [0.0, -0.02, 0.0]);
    plane.transform.scale = [7.5, 1.0, 7.5];
    let render_camera = camera::default_camera("render".into());
    let document = StageDocument::from_parts(
      vec![box_node, sphere, cylinder, plane],
      vec![render_camera],
      Some("render".into()),
    )?;
    let mut editor = SceneEditor::new(document);
    editor.set_selection(Some("box".into()))?;
    editor.set_tool(StageTool::Translate);
    editor.set_viewport_camera(camera.session_camera())?;
    Ok(Self {
      editor,
      assets: Assets::new(),
      asset_directory: PathBuf::from("."),
      maybe_project_path: None,
      maybe_project_job: None,
      maybe_project_error: None,
      maybe_open_started: None,
      frame_project_after_load: false,
      gpu_asset_issues: Vec::new(),
      gpu_asset_issue_count: 0,
      camera,
      camera_inspector: false,
      camera_view: false,
      capture: Capture::new(),
      space: Space::World,
      snap: true,
      axis: Axis::X,
      outliner_page: 0,
      next_node: 1,
      maybe_notice: None,
      maybe_gesture: None,
      maybe_rect: None,
      revision: 1,
      maybe_worker: None,
      maybe_busy: None,
      maybe_image: None,
      maybe_render_error: None,
    })
  }

  pub fn view(&self, width: f32, height: f32) -> Node {
    let document = self.editor.document();
    let session = self.editor.session();
    let selected = session.maybe_selected_node.as_deref();
    let nodes = document
      .nodes()
      .iter()
      .map(|node| {
        let selected = selected == Some(node.id.as_str());
        let status = self.asset_status(node);
        view::ObjectRow {
          id: &node.id,
          name: &node.name,
          kind: node_kind(node),
          visible: node.visible,
          locked: node.locked,
          supported: shape(node).is_some() || matches!(status, Some(view::ModelStatus::Ready)),
          maybe_model: status,
          selected,
        }
      })
      .collect();
    let highlighted = selected.and_then(|id| document.node(id));
    let transform = session
      .maybe_drag_preview
      .as_ref()
      .map(|preview| preview.transform)
      .or_else(|| highlighted.map(|node| node.transform));
    let fields = std::array::from_fn(|index| {
      transform.map_or_else(String::new, |transform| Field::at(index).display(transform))
    });
    let render_state = self
      .maybe_render_error
      .as_deref()
      .or_else(|| self.maybe_image.is_none().then_some("Preparing 3D viewport…"));
    view::view(
      view::Panel {
        image: self.maybe_image.as_ref().map(|(_, image)| image.clone()),
        render_state,
        render_error: self.maybe_render_error.is_some(),
        nodes,
        page: self.outliner_page,
        tool: session.tool,
        space: self.space,
        snap: self.snap,
        can_undo: self.editor.can_undo(),
        can_redo: self.editor.can_redo(),
        can_edit: self.selected_pose().is_some_and(|(_, pose)| pose.can_transform()),
        fields,
        notice: self.maybe_notice.as_deref(),
        maybe_project_name: self.project_name(),
        project_busy: self.project_busy(),
        asset_capacity: self.gpu_asset_issue_count,
        camera: view::CameraPanel {
          maybe_camera: document.render_camera(),
          inspector: self.camera_inspector,
          preview: self.camera_view,
          can_capture: self.can_capture(),
          can_retry: self.capture.can_retry(),
          output: self.capture.status(),
        },
      },
      width,
      height,
    )
  }

  pub fn layout(&mut self, maybe_rect: Option<Rect<Logical>>, scale: f32) {
    let next = maybe_rect.map(|rect| ViewportRect {
      origin: Vec2::new(rect.origin.x.get(), rect.origin.y.get()),
      size: Vec2::new(rect.size.width.get(), rect.size.height.get()),
      scale,
    });
    if next != self.maybe_rect {
      if next.is_some() {
        self.cancel_gesture();
        self.invalidate();
      }
      self.maybe_rect = next;
    }
    if self.frame_project_after_load
      && !self.assets.has_loading_models()
      && let Some(rect) = self.maybe_rect
    {
      self.frame_project_after_load = false;
      self.frame_scene(rect);
    }
  }

  pub fn poll(&mut self) {
    self.poll_project();
    let capture_pending = self.capture.pending();
    self.capture.poll();
    if capture_pending && !self.capture.pending() {
      self.maybe_notice = None;
    }
    if self.assets.poll(self.editor.session().maybe_selected_node.as_deref()) {
      if self
        .maybe_notice
        .as_deref()
        .is_some_and(|notice| notice.starts_with("Loading "))
        && let Some(node) = self.selected_node()
      {
        self.maybe_notice = match self.assets.status(&node.id) {
          Some(AssetStatus::Ready) => Some(format!("{} loaded.", node.name)),
          Some(AssetStatus::Failed(_)) => Some(format!("{} could not load. See the Outliner.", node.name)),
          _ => self.maybe_notice.take(),
        };
      }
      self.invalidate();
    }
    let Some(worker) = &self.maybe_worker else { return };
    let result = match worker.try_receive() {
      Ok(Some(result)) => result,
      Ok(None) => return,
      Err(error) => {
        self.render_error(error);
        return;
      },
    };
    self.maybe_busy = None;
    let pixels = match result.pixels {
      Ok(pixels) => pixels,
      Err(error) => {
        self.render_error(error);
        return;
      },
    };
    let stamp = result.stamp;
    if stamp.scene != self.assets.scene() {
      return;
    }
    self.gpu_asset_issues = pixels.asset_issues;
    self.gpu_asset_issue_count = pixels.asset_issue_count;
    let wrapped = Instant::now();
    match Rgba8Image::new(IMAGE_KEY, stamp.revision, pixels.width, pixels.height, pixels.bytes) {
      Ok(image) => {
        log::debug!(
          "Stage frame {} {}x{} worker_ms={:.3} readback_ms={:.3} delivery_ms={:.3} image_ms={:.3}",
          stamp.revision,
          pixels.width,
          pixels.height,
          pixels.elapsed.as_secs_f64() * 1000.0,
          pixels.readback.as_secs_f64() * 1000.0,
          stamp.sent.elapsed().as_secs_f64() * 1000.0,
          wrapped.elapsed().as_secs_f64() * 1000.0,
        );
        self.maybe_image = Some((stamp, image));
      },
      Err(error) => self.render_error(error.to_string()),
    }
  }

  pub fn deadline(&self, now: Instant) -> Option<Instant> {
    (self.maybe_busy.is_some() || self.project_busy() || self.assets.needs_poll() || self.capture.pending())
      .then_some(now + RENDER_POLL)
  }

  pub fn screenshot_ready(&self) -> Result<bool, &str> {
    if let Some(error) = self
      .maybe_render_error
      .as_deref()
      .or(self.maybe_project_error.as_deref())
    {
      return Err(error);
    }
    Ok(
      !self.project_busy()
        && !self.assets.has_loading_models()
        && self
          .maybe_image
          .as_ref()
          .is_some_and(|(stamp, _)| stamp.revision == self.revision),
    )
  }

  pub fn frame_presented(&mut self) {
    if self.maybe_open_started.is_some()
      && self.screenshot_ready().unwrap_or(false)
      && let Some(started) = self.maybe_open_started.take()
    {
      log::info!(
        "Stage project first complete presentation load_ms={:.2}",
        started.elapsed().as_secs_f64() * 1000.0
      );
    }
  }

  pub fn activate(&mut self, action: StageAction) {
    if matches!(
      action,
      StageAction::Viewport
        | StageAction::Edit(_)
        | StageAction::ImportGlb
        | StageAction::OpenProject
        | StageAction::SaveProject
        | StageAction::CapturePng
        | StageAction::RetryCapture
    ) {
      return;
    }
    self.cancel_gesture();
    self.maybe_notice = None;
    if let Err(error) = self.apply_action(action) {
      self.maybe_notice = Some(error.to_string());
    }
  }

  pub fn step_outliner(&mut self, id: &str, key: NamedKey) -> Option<String> {
    let nodes = self.editor.document().nodes();
    let current = nodes.iter().position(|node| node.id == id)?;
    let next = match key {
      NamedKey::ArrowUp => current.saturating_sub(1),
      NamedKey::ArrowDown => (current + 1).min(nodes.len() - 1),
      NamedKey::Home => 0,
      NamedKey::End => nodes.len() - 1,
      _ => return None,
    };
    let id = nodes[next].id.clone();
    self.activate(StageAction::Select(id.clone()));
    Some(id)
  }

  pub fn project_busy(&self) -> bool {
    self.maybe_project_job.is_some()
  }

  pub fn capture_pending(&self) -> bool {
    self.capture.pending()
  }

  pub fn can_capture(&self) -> bool {
    !self.project_busy() && !self.capture_pending() && self.editor.document().render_camera().is_some()
  }

  pub fn capture_focus(&self) -> StageAction {
    if !self.can_capture() {
      StageAction::Viewport
    } else if self.capture.can_retry() {
      StageAction::RetryCapture
    } else {
      StageAction::CapturePng
    }
  }

  pub fn capture_png(&mut self, path: PathBuf) {
    self.maybe_notice = None;
    match self.capture_input() {
      Ok(input) => self.capture.start(input, path),
      Err(error) => self.capture.failed(error),
    }
  }

  pub fn capture_dialog_cancelled(&mut self) {
    self.maybe_notice = None;
    self.capture.failed("PNG save cancelled. Retry to choose a destination.".into());
  }

  pub fn preview_for_diagnostics(&mut self) {
    self.camera_inspector = true;
    self.camera_view = true;
    self.invalidate();
  }

  pub fn scene_generation(&self) -> u64 {
    self.assets.scene()
  }

  pub fn project_name(&self) -> Option<&str> {
    self.maybe_project_path.as_ref()?.file_name()?.to_str()
  }

  pub fn open_project(&mut self, path: PathBuf) {
    match std::path::absolute(path) {
      Ok(path) => self.start_project(ProjectTask::Open(path), "Opening Stage project…"),
      Err(error) => self.project_error(format!("Could not resolve the Stage project path. {error}")),
    }
  }

  pub fn save_project(&mut self, path: PathBuf) {
    let snapshot = Box::new(self.editor.document().clone());
    self.start_project(
      ProjectTask::Save {
        path,
        source: self.asset_directory.clone(),
        snapshot,
      },
      "Saving Stage project…",
    );
  }

  pub fn import_glb(&mut self, path: PathBuf, maybe_drop: Option<Point<Logical>>) -> bool {
    let position = if let Some(drop) = maybe_drop {
      if !self.maybe_rect.is_some_and(|rect| rect.contains(to_vec(drop))) {
        return false;
      }
      let Some(projection) = self.displayed_projection() else {
        self.maybe_notice = Some("Wait for the viewport to finish drawing before dropping the file.".into());
        return true;
      };
      let Some(ray) = projection.ray(to_vec(drop)) else {
        return false;
      };
      let Some(distance) = self
        .scene_hit(ray, true)
        .map(|(_, distance)| distance)
        .or_else(|| ray.ground_distance())
      else {
        self.maybe_notice = Some("Aim at the ground or a visible surface to place a model.".into());
        return true;
      };
      ray.point(distance)
    } else {
      Vec3::ZERO
    };
    self.cancel_gesture();
    self.frame_project_after_load = false;
    if self.editor.document().nodes().len() >= project::MAX_PROJECT_NODES {
      self.maybe_notice = Some(format!("This Stage can hold {} objects.", project::MAX_PROJECT_NODES));
      return true;
    }
    let absolute = match std::path::absolute(&path) {
      Ok(path) => path,
      Err(error) => {
        self.maybe_notice = Some(format!("Could not resolve the model path. {error}"));
        return true;
      },
    };
    let Some(reference) = absolute.to_str() else {
      self.maybe_notice = Some("The model path could not be stored as text.".into());
      return true;
    };
    let name = path.file_stem().and_then(|stem| stem.to_str()).unwrap_or("GLB model");
    let (id, _) = self.next_object_id("asset");
    let mut node = StageNode::new(
      &id,
      name,
      NodeKind::Asset {
        reference: AssetReference::LocalPath(reference.into()),
      },
    );
    node.transform.position = position.to_array().map(f64::from);
    match self
      .editor
      .execute(SceneCommand::AddNode(node))
      .and_then(|_| self.select(Some(id)))
    {
      Ok(()) => {
        self.assets.sync(self.editor.document(), &self.asset_directory);
        self.maybe_notice = Some(
          if self.selected_node().is_some_and(|node| self.assets.model(&node.id).is_some()) {
            format!("{name} added.")
          } else {
            format!("Loading {name}…")
          },
        );
      },
      Err(error) => self.maybe_notice = Some(error.to_string()),
    }
    true
  }

  pub fn field_value(&self, field: NumberField) -> Option<String> {
    match field {
      NumberField::Object(field) => {
        let (node, pose) = self.selected_pose()?;
        pose.can_transform().then(|| field.display(node.transform))
      },
      NumberField::Camera(field) => self.editor.document().render_camera().map(|camera| field.display(camera)),
    }
  }

  pub fn set_number(&mut self, field: NumberField, text: &str) -> bool {
    self.maybe_notice = None;
    let field = match field {
      NumberField::Object(field) => field,
      NumberField::Camera(field) => return self.set_camera_number(field, text.trim()),
    };
    let Some((node, pose)) = self.selected_pose() else {
      return false;
    };
    if !pose.can_transform() {
      return false;
    }
    let Ok(value) = text.trim().parse::<f64>() else {
      self.maybe_notice = Some("Enter a finite number for the transform.".into());
      return false;
    };
    if !value.is_finite() || value.abs() > MAX_EDIT_MAGNITUDE {
      self.maybe_notice = Some("Enter a transform value between −10,000 and 10,000.".into());
      return false;
    }
    let mut transform = node.transform;
    let value = if field.group == FieldGroup::Rotation {
      value.to_radians()
    } else {
      value
    };
    field.values_mut(&mut transform)[field.axis.index()] = value;
    self.commit_transform(node.id.clone(), transform)
  }

  pub fn pointer_button(&mut self, button: StageButton, pressed: bool, point: Point<Logical>) -> bool {
    let point = to_vec(point);
    if !pressed {
      let matches_button = match &self.maybe_gesture {
        Some(Gesture::Transform(_)) => button == StageButton::Select,
        Some(Gesture::Camera { button: active, .. }) => *active == button,
        None => false,
      };
      if matches_button {
        self.pointer_move_vec(point);
        if matches!(self.maybe_gesture.take(), Some(Gesture::Transform(_))) {
          match self.editor.commit_transform() {
            Ok(true) => self.maybe_notice = Some("Transform updated.".into()),
            Ok(false) => {},
            Err(error) => self.maybe_notice = Some(error.to_string()),
          }
          self.invalidate();
        }
      }
      return matches_button;
    }
    if !self.maybe_rect.is_some_and(|rect| rect.contains(point)) {
      return false;
    }
    if self.maybe_gesture.is_some() {
      return true;
    }
    self.maybe_notice = None;
    if button == StageButton::Select {
      if let Some(projection) = self.displayed_projection().filter(|projection| projection.rect.contains(point)) {
        self.begin_selection(projection, point);
      }
    } else if !self.camera_view {
      self.frame_project_after_load = false;
      self.maybe_gesture = Some(Gesture::Camera { button, last: point });
    }
    true
  }

  pub fn pointer_move(&mut self, point: Point<Logical>) -> bool {
    self.pointer_move_vec(to_vec(point))
  }

  pub fn wheel(&mut self, point: Point<Logical>, steps: f32) -> bool {
    if self.maybe_rect.is_none_or(|rect| !rect.contains(to_vec(point))) {
      return false;
    }
    if !self.camera_view && self.maybe_gesture.is_none() {
      self.camera.zoom(steps);
      self.camera_changed();
    }
    true
  }

  pub fn cancel_gesture(&mut self) -> bool {
    let active = self.maybe_gesture.take().is_some();
    if self.editor.cancel_transform() {
      self.invalidate();
    }
    active
  }

  pub fn key(
    &mut self,
    key: &Key<&str>,
    modifiers: ModifiersState,
    shortcut: bool,
    repeat: bool,
    viewport_focused: bool,
  ) -> bool {
    if *key == Key::Named(NamedKey::Escape) {
      return self.cancel_gesture();
    }
    if shortcut {
      if let Key::Character(letter) = key
        && (letter.eq_ignore_ascii_case("z") || letter.eq_ignore_ascii_case("y"))
      {
        if !repeat {
          self.activate(if letter.eq_ignore_ascii_case("y") || modifiers.shift_key() {
            StageAction::Redo
          } else {
            StageAction::Undo
          });
        }
        return true;
      }
      return false;
    }
    if !viewport_focused || modifiers.alt_key() || modifiers.super_key() {
      return false;
    }
    let offset = match key {
      Key::Named(NamedKey::ArrowLeft) => Some(-Vec2::X),
      Key::Named(NamedKey::ArrowRight) => Some(Vec2::X),
      Key::Named(NamedKey::ArrowUp) => Some(-Vec2::Y),
      Key::Named(NamedKey::ArrowDown) => Some(Vec2::Y),
      _ => None,
    };
    if let Some(offset) = offset {
      if self.camera_view {
        return true;
      }
      self.cancel_gesture();
      if modifiers.shift_key() {
        let height = self.maybe_rect.map_or(1.0, |rect| rect.size.y);
        self.camera.pan(offset * 20.0, height);
      } else {
        self.camera.orbit(offset * 0.10);
      }
      self.camera_changed();
      return true;
    }
    let action = match key {
      Key::Named(NamedKey::Delete) => StageAction::Delete,
      Key::Character("w" | "W") => StageAction::Tool(StageTool::Translate),
      Key::Character("e" | "E") => StageAction::Tool(StageTool::Rotate),
      Key::Character("r" | "R") => StageAction::Tool(StageTool::Scale),
      Key::Character("q" | "Q") => StageAction::Tool(StageTool::Select),
      Key::Character("f" | "F") => StageAction::Frame,
      Key::Character("h" | "H") => StageAction::ToggleVisibility,
      Key::Character("l" | "L") => StageAction::ToggleLock,
      Key::Character(value @ ("x" | "X" | "y" | "Y" | "z" | "Z")) => {
        self.axis = match value.as_bytes().first().map(u8::to_ascii_lowercase) {
          Some(b'x') => Axis::X,
          Some(b'y') => Axis::Y,
          _ => Axis::Z,
        };
        self.maybe_notice = Some(format!("{:?} axis selected.", self.axis));
        return true;
      },
      Key::Character(value @ ("[" | "]")) => {
        self.nudge(if *value == "[" { -1.0 } else { 1.0 });
        return true;
      },
      Key::Character(value @ ("+" | "=" | "-")) => {
        if self.camera_view {
          return true;
        }
        self.cancel_gesture();
        self.camera.zoom(if *value == "-" { -1.0 } else { 1.0 });
        self.camera_changed();
        return true;
      },
      _ => return false,
    };
    if !repeat {
      self.activate(action);
    }
    true
  }

  fn apply_action(&mut self, action: StageAction) -> Result<(), StageError> {
    let changes_membership = matches!(
      &action,
      StageAction::Add(_) | StageAction::Delete | StageAction::Undo | StageAction::Redo
    );
    match action {
      StageAction::CameraSettings => {
        if self.editor.document().render_camera().is_none() {
          self.create_render_camera()?;
          self.camera_inspector = true;
        } else {
          self.camera_inspector = !self.camera_inspector;
        }
      },
      StageAction::ToggleCameraView if self.editor.document().render_camera().is_some() => {
        self.camera_view = !self.camera_view;
        self.maybe_image = None;
      },
      StageAction::CancelCapture => self.capture.cancel(),
      StageAction::UploadCapture => self.capture.upload(),
      StageAction::RetryAsset(id) => {
        let retried = self.assets.retry(&id);
        if retried || self.assets.model(&id).is_some() {
          self.select(Some(id))?;
          self.sync_outliner();
          self.maybe_notice = Some(
            if retried {
              "Loading model…"
            } else {
              "Retrying model upload…"
            }
            .into(),
          );
        }
      },
      StageAction::Add(shape) => self.add_primitive(shape)?,
      StageAction::Select(id) => self.select(Some(id))?,
      StageAction::Tool(tool) => self.editor.set_tool(tool),
      StageAction::ToggleSpace => {
        self.space = if self.space == Space::World {
          Space::Local
        } else {
          Space::World
        };
        self.maybe_notice = Some(format!("{:?} axes.", self.space));
      },
      StageAction::ToggleSnap => {
        self.snap = !self.snap;
        self.maybe_notice = Some(if self.snap { "Snapping on." } else { "Snapping off." }.into());
      },
      StageAction::Frame if !self.camera_view => self.frame_selection(),
      StageAction::Undo => {
        if self.editor.undo()? {
          self.maybe_notice = Some("Change undone.".into());
          self.sync_outliner();
        }
      },
      StageAction::Redo => {
        if self.editor.redo()? {
          self.maybe_notice = Some("Change redone.".into());
          self.sync_outliner();
        }
      },
      StageAction::Delete => {
        if let Some(node) = self.selected_node() {
          let notice = format!("{} deleted.", node.name);
          self.editor.execute(SceneCommand::RemoveNode { id: node.id.clone() })?;
          self.maybe_notice = Some(notice);
          self.sync_outliner();
        }
      },
      StageAction::ToggleLock | StageAction::ToggleVisibility => {
        if let Some(mut node) = self.selected_node().cloned() {
          let state = if action == StageAction::ToggleLock {
            node.locked = !node.locked;
            if node.locked { "locked" } else { "unlocked" }
          } else {
            node.visible = !node.visible;
            if node.visible { "visible" } else { "hidden" }
          };
          let notice = format!("{} is {state}.", node.name);
          self.editor.execute(SceneCommand::ReplaceNode(node))?;
          self.maybe_notice = Some(notice);
        }
      },
      StageAction::OutlinerPage(offset) => {
        self.outliner_page = self
          .outliner_page
          .saturating_add_signed(isize::from(offset))
          .min(self.last_outliner_page());
        return Ok(());
      },
      StageAction::RetryViewport => self.maybe_render_error = None,
      StageAction::Viewport
      | StageAction::Frame
      | StageAction::ToggleCameraView
      | StageAction::Edit(_)
      | StageAction::ImportGlb
      | StageAction::OpenProject
      | StageAction::SaveProject
      | StageAction::CapturePng
      | StageAction::RetryCapture => return Ok(()),
    }
    if changes_membership {
      self.assets.sync(self.editor.document(), &self.asset_directory);
    }
    if self.camera_view && self.editor.document().render_camera().is_none() {
      self.camera_view = false;
      self.maybe_image = None;
    }
    self.invalidate();
    Ok(())
  }

  fn create_render_camera(&mut self) -> Result<(), StageError> {
    let document = self.editor.document();
    let id = (1..=document.cameras().len())
      .map(|number| format!("render-{number}"))
      .find(|id| document.cameras().iter().all(|camera| camera.id != *id))
      .unwrap_or_else(|| format!("render-{}", document.cameras().len() + 1));
    self.editor.execute(SceneCommand::CreateRenderCamera(camera::default_camera(id)))?;
    self.maybe_notice = Some("Render camera added.".into());
    Ok(())
  }

  fn set_camera_number(&mut self, field: CameraField, text: &str) -> bool {
    let Some(mut camera) = self.editor.document().render_camera().cloned() else { return false };
    if let Err(error) = field.set(&mut camera, text) {
      self.maybe_notice = Some(error);
      return false;
    }
    match self.editor.execute(SceneCommand::SetCamera(camera)) {
      Ok(changed) => {
        if changed {
          self.maybe_notice = Some("Render camera updated.".into());
          self.invalidate();
        }
        true
      },
      Err(error) => {
        self.maybe_notice = Some(error.to_string());
        false
      },
    }
  }

  fn add_primitive(&mut self, shape: PrimitiveKind) -> Result<(), StageError> {
    if self.editor.document().nodes().len() >= project::MAX_PROJECT_NODES {
      self.maybe_notice = Some(format!("This Stage can hold {} objects.", project::MAX_PROJECT_NODES));
      return Ok(());
    }
    let (id, number) = self.next_object_id("primitive");
    let name = format!("{} {number}", primitive_name(shape));
    let angle = number as f64 * 2.4;
    let height = if shape == PrimitiveKind::Plane { 0.01 } else { 0.5 };
    let node = primitive(&id, &name, shape, [2.2 * angle.cos(), height, 2.2 * angle.sin()]);
    self.editor.execute(SceneCommand::AddNode(node))?;
    self.select(Some(id))?;
    self.maybe_notice = Some(format!("{name} added."));
    Ok(())
  }

  fn next_object_id(&mut self, prefix: &str) -> (String, u64) {
    loop {
      let number = self.next_node;
      self.next_node = number.wrapping_add(1);
      let id = format!("{prefix}-{number}");
      if self.editor.document().node(&id).is_none() {
        return (id, number);
      }
    }
  }

  fn begin_selection(&mut self, projection: Projection, point: Vec2) {
    let maybe_drag = self.selected_pose().and_then(|(node, pose)| {
      let gizmo = Gizmo::new(pose, projection, self.editor.session().tool, self.space)?;
      Some((node.id.clone(), gizmo.drag(point, node.transform)?))
    });
    if let Some((id, drag)) = maybe_drag {
      match self.editor.begin_transform(&id) {
        Ok(()) => {
          self.axis = drag.axis();
          self.maybe_gesture = Some(Gesture::Transform(Box::new(drag)));
          self.invalidate();
        },
        Err(error) => self.maybe_notice = Some(error.to_string()),
      }
      return;
    }
    let maybe_id = projection
      .ray(point)
      .and_then(|ray| self.scene_hit(ray, false))
      .map(|(node, _)| node.id.clone());
    if let Err(error) = self.select(maybe_id) {
      self.maybe_notice = Some(error.to_string());
    }
  }

  fn pointer_move_vec(&mut self, point: Vec2) -> bool {
    match self.maybe_gesture.as_mut() {
      Some(Gesture::Transform(drag)) => {
        if let Some(transform) = drag.preview(point, self.snap) {
          if let Err(error) = self.editor.preview_transform(transform) {
            self.maybe_notice = Some(error.to_string());
          }
          self.invalidate();
        }
      },
      Some(Gesture::Camera { button, last }) => {
        let delta = point - *last;
        *last = point;
        if *button == StageButton::Orbit {
          self.camera.orbit(delta * 0.009);
        } else {
          let height = self.maybe_rect.map_or(1.0, |rect| rect.size.y);
          self.camera.pan(delta, height);
        }
        self.camera_changed();
      },
      None => return false,
    }
    true
  }

  fn frame_selection(&mut self) {
    if let Some(rect) = self.maybe_rect
      && let Some((node, pose)) = self.selected_pose()
      && pose.visible
      && let Some((min, max)) = self.model_bounds(node)
    {
      let (min, max) = pose.world_bounds(min, max);
      self.camera.frame((min + max) * 0.5, (max - min).length() * 0.4, rect);
      self.camera_changed();
      self.maybe_notice = Some("Selected object framed.".into());
    }
  }

  fn nudge(&mut self, sign: f32) {
    self.cancel_gesture();
    let tool = self.editor.session().tool;
    let magnitude = match tool {
      StageTool::Select => return,
      StageTool::Translate => {
        if self.snap {
          0.25
        } else {
          0.05
        }
      },
      StageTool::Rotate => {
        if self.snap {
          15.0_f32.to_radians()
        } else {
          1.0_f32.to_radians()
        }
      },
      StageTool::Scale => {
        if self.snap {
          0.1
        } else {
          0.02
        }
      },
    };
    if let Some((node, pose)) = self.selected_pose()
      && let Some(transform) = transform_along_axis(
        node.transform,
        pose,
        tool,
        self.space,
        self.axis,
        magnitude * sign,
        self.snap,
      )
    {
      self.commit_transform(node.id.clone(), transform);
    }
  }

  fn commit_transform(&mut self, id: String, transform: Transform) -> bool {
    match self.editor.execute(SceneCommand::SetTransform { id, transform }) {
      Ok(changed) => {
        if changed {
          self.maybe_notice = Some("Transform updated.".into());
          self.invalidate();
        }
        true
      },
      Err(error) => {
        self.maybe_notice = Some(error.to_string());
        false
      },
    }
  }

  fn select(&mut self, maybe_id: Option<String>) -> Result<(), StageError> {
    if maybe_id != self.editor.session().maybe_selected_node {
      self.editor.set_selection(maybe_id)?;
      self.sync_outliner();
      self.maybe_notice = Some(self.selected_node().map_or_else(
        || "Selection cleared.".into(),
        |node| format!("{} selected.", node.name),
      ));
      self.invalidate();
    }
    Ok(())
  }

  fn selected_node(&self) -> Option<&StageNode> {
    let id = self.editor.session().maybe_selected_node.as_deref()?;
    self.editor.document().node(id)
  }

  fn selected_pose(&self) -> Option<(&StageNode, Pose)> {
    let node = self.selected_node()?;
    let pose = world_pose(
      self.editor.document(),
      &node.id,
      self.editor.session().maybe_drag_preview.as_ref(),
    )?;
    Some((node, pose))
  }

  fn asset_status(&self, node: &StageNode) -> Option<view::ModelStatus<'_>> {
    Some(match self.assets.status(&node.id)? {
      AssetStatus::Loading => view::ModelStatus::Loading,
      AssetStatus::Failed(error) => view::ModelStatus::Failed(error),
      AssetStatus::Ready => {
        if let Some(error) = self.gpu_issue(&node.id) {
          view::ModelStatus::Failed(error)
        } else {
          view::ModelStatus::Ready
        }
      },
    })
  }

  fn gpu_issue(&self, id: &str) -> Option<&str> {
    let (key, _) = self.assets.model(id)?;
    self
      .gpu_asset_issues
      .iter()
      .find(|issue| issue.key == key)
      .map(|issue| issue.message.as_str())
  }

  fn model_bounds(&self, node: &StageNode) -> Option<(Vec3, Vec3)> {
    if let Some(half) = shape(node).and_then(primitive_half_extent) {
      return Some((-half, half));
    }
    let (key, asset) = self.assets.model(&node.id)?;
    if self.gpu_asset_issues.iter().any(|issue| issue.key == key) {
      return None;
    }
    Some((Vec3::from_array(asset.bounds.min), Vec3::from_array(asset.bounds.max)))
  }

  fn scene_hit(&self, ray: Ray, use_surface: bool) -> Option<(&StageNode, f32)> {
    let document = self.editor.document();
    let mut maybe_nearest: Option<(&StageNode, f32)> = None;
    for node in document.nodes() {
      let Some((min, max)) = self.model_bounds(node) else {
        continue;
      };
      let Some(pose) = world_pose(document, &node.id, None).filter(|pose| pose.visible) else {
        continue;
      };
      let Some(bounds) = ray.bounds_distance(pose, min, max) else {
        continue;
      };
      let nearest = maybe_nearest.map_or(f32::INFINITY, |(_, distance)| distance);
      if bounds >= nearest {
        continue;
      }
      let distance = if !use_surface {
        Some(bounds)
      } else if let Some(shape) = shape(node) {
        ray.primitive_surface(pose, shape)
      } else {
        ray
          .in_model(pose.matrix)
          .zip(self.assets.model(&node.id))
          .and_then(|(ray, (_, asset))| mesh_surface(ray, asset))
      };
      if let Some(distance) = distance.filter(|distance| *distance < nearest) {
        maybe_nearest = Some((node, distance));
      }
    }
    maybe_nearest
  }

  fn frame_scene(&mut self, rect: ViewportRect) {
    let document = self.editor.document();
    let bounds = document
      .nodes()
      .iter()
      .filter_map(|node| {
        let pose = world_pose(document, &node.id, None).filter(|pose| pose.visible)?;
        let (min, max) = self.model_bounds(node)?;
        Some(pose.world_bounds(min, max))
      })
      .reduce(|(min, max), (other_min, other_max)| (min.min(other_min), max.max(other_max)));
    if let Some((min, max)) = bounds {
      self.camera.frame((min + max) * 0.5, (max - min).length() * 0.5, rect);
      self.camera_changed();
    }
  }

  fn start_project(&mut self, task: ProjectTask, message: &str) {
    if self.project_busy() {
      return;
    }
    self.maybe_project_error = None;
    match ProjectJob::start(task) {
      Ok(job) => {
        self.maybe_project_job = Some(job);
        self.maybe_notice = Some(message.into());
      },
      Err(error) => self.project_error(error),
    }
  }

  fn poll_project(&mut self) {
    let Some(result) = self.maybe_project_job.as_ref().and_then(ProjectJob::poll) else {
      return;
    };
    self.maybe_project_job = None;
    match result {
      Ok(ProjectCompleted::Open {
        path,
        document,
        started,
      }) => {
        self.cancel_gesture();
        self.asset_directory = project::directory(&path).to_owned();
        self.assets.replace_scene(&document, &self.asset_directory);
        self.editor = SceneEditor::new(*document);
        self.editor.set_tool(StageTool::Translate);
        self.camera_view &= self.editor.document().render_camera().is_some();
        self.camera = OrbitCamera::new(Vec3::new(0.0, 0.42, 0.0), 0.65, 0.55, 7.1);
        self.camera_changed();
        let selection = self.editor.document().nodes().first().map(|node| node.id.clone());
        let _ = self.editor.set_selection(selection);
        self.outliner_page = 0;
        self.frame_project_after_load = true;
        self.maybe_image = None;
        self.maybe_open_started = Some(started);
        self.gpu_asset_issues.clear();
        self.gpu_asset_issue_count = 0;
        self.maybe_project_path = Some(path);
        self.maybe_notice = Some("Stage project opened.".into());
      },
      Ok(ProjectCompleted::Save(path)) => {
        self.maybe_project_path = Some(path);
        self.maybe_notice = Some("Stage project saved.".into());
      },
      Err(error) => self.project_error(error),
    }
  }

  fn project_error(&mut self, error: String) {
    self.maybe_notice = Some(error.clone());
    self.maybe_project_error = Some(error);
  }

  fn sync_outliner(&mut self) {
    let nodes = self.editor.document().nodes();
    self.outliner_page = self
      .editor
      .session()
      .maybe_selected_node
      .as_ref()
      .and_then(|id| nodes.iter().position(|node| &node.id == id))
      .map_or_else(
        || self.outliner_page.min(self.last_outliner_page()),
        |index| index / view::OBJECTS_PER_PAGE,
      );
  }

  fn last_outliner_page(&self) -> usize {
    self.editor.document().nodes().len().saturating_sub(1) / view::OBJECTS_PER_PAGE
  }

  fn camera_changed(&mut self) {
    self.frame_project_after_load = false;
    if let Err(error) = self.editor.set_viewport_camera(self.camera.session_camera()) {
      self.maybe_notice = Some(error.to_string());
    }
    self.invalidate();
  }

  fn displayed_projection(&self) -> Option<Projection> {
    let (stamp, _) = self.maybe_image.as_ref()?;
    if stamp.revision != self.revision {
      return None;
    }
    Some(stamp.projection)
  }

  fn invalidate(&mut self) {
    self.revision = self.revision.wrapping_add(1);
  }

  pub fn request_frame(&mut self) {
    let Some(rect) = self.maybe_rect else { return };
    if self.maybe_busy.is_some()
      || self.maybe_render_error.is_some()
      || self
        .maybe_image
        .as_ref()
        .is_some_and(|(stamp, _)| stamp.revision == self.revision)
    {
      return;
    }
    let preview = self
      .camera_view
      .then(|| self.editor.document().render_camera().and_then(|camera| render_camera_projection(camera, rect)))
      .flatten();
    if self.camera_view && preview.is_none() {
      self.camera_view = false;
      self.maybe_notice = Some("Adjust the render camera position, rotation, or focal length to use its preview.".into());
    }
    let Some(projection) = preview.or_else(|| self.camera.project(rect)) else {
      return;
    };
    if self.maybe_worker.is_none() {
      match Worker::start() {
        Ok(worker) => self.maybe_worker = Some(worker),
        Err(error) => {
          self.render_error(error);
          return;
        },
      }
    }
    let stamp = Stamp {
      projection,
      revision: self.revision,
      scene: self.assets.scene(),
      sent: Instant::now(),
    };
    let input = self.render_input(projection);
    if let Some(worker) = &self.maybe_worker {
      match worker.submit(Job { stamp, input }) {
        Ok(()) => self.maybe_busy = Some(stamp),
        Err(error) => self.render_error(error),
      }
    }
  }

  fn render_input(&mut self, projection: Projection) -> RenderInput {
    let rect = projection.rect;
    let scale = rect.scale.min(MAX_TEXTURE_EDGE / rect.size.max_element());
    let session = self.editor.session();
    let document = self.editor.document();
    let (objects, assets) = render_geometry(
      document,
      session.maybe_drag_preview.as_ref(),
      session.maybe_selected_node.as_deref(),
      |id| self.assets.model_for_render(id),
    );
    let mut overlays = if self.camera_view {
      Vec::new()
    } else {
      document.render_camera().map_or_else(Vec::new, |camera| camera::guides(camera, projection))
    };
    if let Some(gizmo) = self
      .selected_pose()
      .filter(|(node, _)| self.model_bounds(node).is_some())
      .and_then(|(_, pose)| Gizmo::new(pose, projection, session.tool, self.space))
    {
      let active = match &self.maybe_gesture {
        Some(Gesture::Transform(drag)) => Some(drag.axis()),
        _ => None,
      };
      overlays.extend(overlay_vertices(gizmo, rect, session.tool, active));
    }
    RenderInput {
      width: (rect.size.x * scale).round().max(1.0) as u32,
      height: (rect.size.y * scale).round().max(1.0) as u32,
      view_projection: projection.view_projection.to_cols_array_2d(),
      eye: projection.eye.to_array(),
      objects,
      assets,
      overlays,
      palette: stage_palette(),
    }
  }

  fn capture_input(&self) -> Result<RenderInput, String> {
    let document = self.editor.document();
    let camera = document.render_camera().ok_or("Add a render camera, then retry the PNG capture.")?;
    let size = camera.output();
    let CameraOutput { width, height } = CameraOutput::new(size.width, size.height).map_err(|error| error.to_string())?;
    let rect = ViewportRect { origin: Vec2::ZERO, size: Vec2::new(width as f32, height as f32), scale: 1.0 };
    let projection = render_camera_projection(camera, rect)
      .ok_or("Adjust the render camera position, rotation, or focal length, then retry.")?;
    for node in document.nodes() {
      let pose = world_pose(document, &node.id, None)
        .ok_or_else(|| format!("Adjust the transform of {}, then retry the PNG capture.", node.name))?;
      if !pose.visible {
        continue;
      }
      match &node.kind {
        NodeKind::Asset { .. } if self.assets.model(&node.id).is_none() => {
          return Err(format!("Load {} in the Outliner or hide it, then retry the PNG capture.", node.name));
        },
        NodeKind::Placeholder { .. } | NodeKind::Primitive { .. } if shape(node).is_none() => {
          return Err(format!("Hide the unsupported object {}, then retry the PNG capture.", node.name));
        },
        _ => {},
      }
    }
    // Only committed transforms, camera optics and immutable decoded asset handles cross the worker boundary.
    let (objects, assets) = render_geometry(document, None, None, |id| self.assets.snapshot_model(id));
    Ok(RenderInput {
      width,
      height,
      view_projection: projection.view_projection.to_cols_array_2d(),
      eye: projection.eye.to_array(),
      objects,
      assets,
      overlays: Vec::new(),
      palette: stage_palette(),
    })
  }

  fn render_error(&mut self, error: String) {
    log::warn!("Stage viewport unavailable: {error}");
    self.maybe_worker = None;
    self.maybe_busy = None;
    self.maybe_image = None;
    self.maybe_render_error = Some(error);
  }
}

impl Field {
  fn at(index: usize) -> Self {
    Self {
      group: [FieldGroup::Position, FieldGroup::Rotation, FieldGroup::Scale][index / 3],
      axis: Axis::ALL[index % 3],
    }
  }

  fn display(self, mut transform: Transform) -> String {
    let mut value = self.values_mut(&mut transform)[self.axis.index()];
    if self.group == FieldGroup::Rotation {
      value = value.to_degrees();
    }
    format_number(value, if self.group == FieldGroup::Rotation { 2 } else { 3 })
  }

  fn values_mut(self, transform: &mut Transform) -> &mut [f64; 3] {
    match self.group {
      FieldGroup::Position => &mut transform.position,
      FieldGroup::Rotation => &mut transform.rotation,
      FieldGroup::Scale => &mut transform.scale,
    }
  }
}

fn render_geometry(
  document: &StageDocument,
  maybe_preview: Option<&DragPreview>,
  maybe_selected: Option<&str>,
  mut model: impl FnMut(&str) -> Option<(u64, Arc<DecodedAsset>)>,
) -> (Vec<RenderObject>, Vec<RenderAsset>) {
  let mut objects = Vec::new();
  let mut assets = Vec::new();
  for node in document.nodes() {
    let Some(pose) = world_pose(document, &node.id, maybe_preview).filter(|pose| pose.visible) else { continue };
    let matrix = pose.matrix.to_cols_array_2d();
    let selected = maybe_selected == Some(node.id.as_str());
    let maybe_color = node.material.maybe_color.as_ref().and_then(material_color);
    if let Some(shape) = shape(node) {
      objects.push(RenderObject {
        shape,
        matrix,
        color: maybe_color.unwrap_or_else(|| components(primitive_color(shape))),
        selected,
      });
    } else if let Some((key, asset)) = model(&node.id) {
      assets.push(RenderAsset {
        key,
        asset,
        matrix,
        selected,
        maybe_color,
        maybe_metallic: node.material.maybe_metalness.map(|metallic| metallic.clamp(0.0, 1.0) as f32),
      });
    }
  }
  (objects, assets)
}

fn stage_palette() -> ViewportPalette {
  ViewportPalette {
    background: components(t::STAGE_BACKGROUND),
    grid: components(t::STAGE_GRID),
    major_grid: components(t::STAGE_GRID_MAJOR),
    outline: components(t::STAGE_OUTLINE),
  }
}

fn format_number(mut value: f64, precision: usize) -> String {
  if value.abs() < 0.5 * 10_f64.powi(-(precision as i32)) {
    value = 0.0;
  }
  format!("{value:.precision$}").trim_end_matches('0').trim_end_matches('.').into()
}

fn overlay_vertices(gizmo: Gizmo, rect: ViewportRect, tool: StageTool, active: Option<Axis>) -> Vec<OverlayVertex> {
  let mut vertices = Vec::with_capacity(gizmo.segments.len() * 12);
  for segment in gizmo.segments {
    let color = components(if active == Some(segment.axis) {
      t::WHITE
    } else {
      match segment.axis {
        Axis::X => t::STAGE_AXIS_X,
        Axis::Y => t::STAGE_AXIS_Y,
        Axis::Z => t::STAGE_AXIS_Z,
      }
    });
    let Some(direction) = (segment.end - segment.start).try_normalize() else {
      continue;
    };
    let normal = direction.perp();
    let mut triangle = |points: [Vec2; 3]| {
      vertices.extend(points.map(|point| OverlayVertex {
        position: rect.ndc(point).to_array(),
        color,
      }));
    };
    let offset = normal * 1.25;
    let (a, b, c, d) = (
      segment.start + offset,
      segment.start - offset,
      segment.end - offset,
      segment.end + offset,
    );
    triangle([a, b, c]);
    triangle([a, c, d]);
    match tool {
      StageTool::Translate => {
        let base = segment.end - direction * 10.0;
        triangle([base + normal * 5.0, base - normal * 5.0, segment.end + direction * 1.5]);
      },
      StageTool::Scale => {
        let center = segment.end;
        let (a, b, c, d) = (
          center + Vec2::new(-4.0, -4.0),
          center + Vec2::new(4.0, -4.0),
          center + Vec2::new(4.0, 4.0),
          center + Vec2::new(-4.0, 4.0),
        );
        triangle([a, b, c]);
        triangle([a, c, d]);
      },
      _ => {},
    }
  }
  vertices
}

fn primitive(id: &str, name: &str, shape: PrimitiveKind, position: [f64; 3]) -> StageNode {
  let mut node = StageNode::new(id, name, NodeKind::Primitive { shape });
  node.transform.position = position;
  let [r, g, b, _] = components(primitive_color(shape));
  node.material.maybe_color = Some(MaterialColor::Rgb(u32::from_be_bytes([
    0,
    (r * 255.0).round() as u8,
    (g * 255.0).round() as u8,
    (b * 255.0).round() as u8,
  ])));
  node
}

fn shape(node: &StageNode) -> Option<PrimitiveKind> {
  let NodeKind::Primitive { shape } = node.kind else {
    return None;
  };
  primitive_half_extent(shape).map(|_| shape)
}

fn node_kind(node: &StageNode) -> &'static str {
  match node.kind {
    NodeKind::Primitive { shape } => primitive_name(shape),
    NodeKind::Group => "Group",
    NodeKind::Asset { .. } => "Asset",
    NodeKind::Placeholder { .. } => "Placeholder",
  }
}

fn primitive_name(shape: PrimitiveKind) -> &'static str {
  match shape {
    PrimitiveKind::Box => "Box",
    PrimitiveKind::Cylinder => "Cylinder",
    PrimitiveKind::Sphere => "Sphere",
    PrimitiveKind::Plane => "Plane",
    PrimitiveKind::Cone => "Cone",
    PrimitiveKind::Donut => "Donut",
    PrimitiveKind::PointLight => "Point light",
    PrimitiveKind::DirectionalLight => "Directional light",
  }
}

fn primitive_color(shape: PrimitiveKind) -> ThemeColor {
  match shape {
    PrimitiveKind::Sphere => t::STAGE_SPHERE,
    PrimitiveKind::Cylinder => t::STAGE_CYLINDER,
    PrimitiveKind::Plane => t::STAGE_PLANE,
    _ => t::STAGE_BOX,
  }
}

fn components(color: ThemeColor) -> [f32; 4] {
  [color.red, color.green, color.blue, color.alpha]
}

fn rgb24(color: u32) -> [f32; 4] {
  let [_, r, g, b] = color.to_be_bytes();
  [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, 1.0]
}

fn material_color(color: &MaterialColor) -> Option<[f32; 4]> {
  match color {
    MaterialColor::Rgb(rgb) => Some(rgb24(*rgb)),
    MaterialColor::Text(hex) => u32::from_str_radix(hex.strip_prefix('#')?.get(..6)?, 16)
      .ok()
      .map(rgb24),
  }
}

fn mesh_surface(ray: Ray, asset: &DecodedAsset) -> Option<f32> {
  asset
    .meshes
    .iter()
    .flat_map(|mesh| {
      mesh.indices.as_chunks::<3>().0.iter().filter_map(|[a, b, c]| {
        let point = |index| {
          mesh
            .vertices
            .get(index as usize)
            .map(|vertex| Vec3::from_array(vertex.position))
        };
        ray.triangle_distance(point(*a)?, point(*b)?, point(*c)?)
      })
    })
    .min_by(f32::total_cmp)
}

fn to_vec(point: Point<Logical>) -> Vec2 {
  Vec2::new(point.x.get(), point.y.get())
}
