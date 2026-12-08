use serde::{Deserialize, Serialize};

use crate::document::{StageCamera, StageDocument, StageError, StageNode, Transform};

/// A single editing session with a validated document and its command history.
pub struct SceneEditor {
  document: StageDocument,
  session: StageSession,
  undo: Vec<Edit>,
  redo: Vec<Edit>,
}

/// Commands describe durable changes. History and previews remain local to the editor.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum SceneCommand {
  AddNode(StageNode),
  /// Replace the named ID in place. Its position in the document stays stable.
  ReplaceNode(StageNode),
  RemoveNode {
    id: String,
  },
  SetTransform {
    id: String,
    transform: Transform,
  },
  /// Update an existing render camera by ID or insert a new one.
  SetCamera(StageCamera),
  /// Create a unique camera and make it the render camera in one history edit.
  CreateRenderCamera(StageCamera),
  RemoveCamera {
    id: String,
  },
  SetRenderCamera {
    maybe_id: Option<String>,
  },
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct StageSession {
  pub maybe_selected_node: Option<String>,
  pub viewport_camera: ViewportCamera,
  pub tool: StageTool,
  pub maybe_drag_preview: Option<DragPreview>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ViewportCamera {
  pub position: [f64; 3],
  pub rotation: [f64; 3],
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum StageTool {
  #[default]
  Select,
  Translate,
  Rotate,
  Scale,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DragPreview {
  pub node_id: String,
  pub transform: Transform,
}

enum Edit {
  Node(Box<EntryEdit<StageNode>>),
  Transform {
    index: usize,
    id: String,
    before: Transform,
    after: Transform,
  },
  Camera(Box<EntryEdit<StageCamera>>),
  CreateRenderCamera {
    index: usize,
    camera: Box<StageCamera>,
    maybe_previous: Option<String>,
  },
  RenderCamera {
    maybe_before: Option<String>,
    maybe_after: Option<String>,
  },
}

struct EntryEdit<T> {
  index: usize,
  maybe_before: Option<T>,
  maybe_after: Option<T>,
}

impl SceneEditor {
  pub fn new(document: StageDocument) -> Self {
    Self {
      document,
      session: StageSession::default(),
      undo: Vec::new(),
      redo: Vec::new(),
    }
  }

  pub fn document(&self) -> &StageDocument {
    &self.document
  }

  pub fn into_document(self) -> StageDocument {
    self.document
  }

  pub fn session(&self) -> &StageSession {
    &self.session
  }

  pub fn set_selection(&mut self, maybe_id: Option<String>) -> Result<(), StageError> {
    if let Some(id) = &maybe_id {
      self.find_node(id)?;
    }
    self.session.maybe_selected_node = maybe_id;
    Ok(())
  }

  pub fn set_viewport_camera(&mut self, camera: ViewportCamera) -> Result<(), StageError> {
    Transform {
      position: camera.position,
      rotation: camera.rotation,
      ..Transform::default()
    }
    .validate("viewport camera")?;
    self.session.viewport_camera = camera;
    Ok(())
  }

  pub fn set_tool(&mut self, tool: StageTool) {
    self.session.tool = tool;
  }

  pub fn can_undo(&self) -> bool {
    !self.undo.is_empty()
  }

  pub fn can_redo(&self) -> bool {
    !self.redo.is_empty()
  }

  /// Applies a validated command. A no-op preserves the redo history and returns `false`.
  pub fn execute(&mut self, command: SceneCommand) -> Result<bool, StageError> {
    self.require_idle()?;
    let Some(edit) = self.prepare(command)? else {
      return Ok(false);
    };
    self.apply(&edit, true)?;
    self.undo.push(edit);
    self.redo.clear();
    Ok(true)
  }

  pub fn undo(&mut self) -> Result<bool, StageError> {
    self.replay(false)
  }

  pub fn redo(&mut self) -> Result<bool, StageError> {
    self.replay(true)
  }

  pub fn begin_transform(&mut self, id: &str) -> Result<(), StageError> {
    self.require_idle()?;
    let (_, node) = self.find_node(id)?;
    if node.locked {
      return Err(StageError::Locked(id.into()));
    }
    self.session.maybe_drag_preview = Some(DragPreview {
      node_id: id.into(),
      transform: node.transform,
    });
    Ok(())
  }

  pub fn preview_transform(&mut self, transform: Transform) -> Result<(), StageError> {
    let preview = self.session.maybe_drag_preview.as_mut().ok_or(StageError::NoGesture)?;
    transform.validate(&preview.node_id)?;
    preview.transform = transform;
    Ok(())
  }

  /// Commits the final preview as one command. Intermediate updates never enter history.
  pub fn commit_transform(&mut self) -> Result<bool, StageError> {
    let preview = self.session.maybe_drag_preview.take().ok_or(StageError::NoGesture)?;
    self.execute(SceneCommand::SetTransform {
      id: preview.node_id,
      transform: preview.transform,
    })
  }

  pub fn cancel_transform(&mut self) -> bool {
    self.session.maybe_drag_preview.take().is_some()
  }

  fn prepare(&self, command: SceneCommand) -> Result<Option<Edit>, StageError> {
    let edit = match command {
      SceneCommand::AddNode(node) => {
        if self.document.node(&node.id).is_some() {
          return Err(StageError::DuplicateNode(node.id));
        }
        self.document.validate_node_edit(&node)?;
        Edit::Node(Box::new(EntryEdit::new(self.document.nodes().len(), None, Some(node))))
      },
      SceneCommand::ReplaceNode(node) => return self.prepare_replacement(node),
      SceneCommand::RemoveNode { id } => {
        let (index, node) = self.find_node(&id)?;
        if node.locked {
          return Err(StageError::Locked(id));
        }
        if self
          .document
          .nodes()
          .iter()
          .any(|child| child.maybe_parent.as_deref() == Some(&id))
        {
          return Err(StageError::HasChildren(id));
        }
        Edit::Node(Box::new(EntryEdit::new(index, Some(node.clone()), None)))
      },
      SceneCommand::SetTransform { id, transform } => {
        let (index, node) = self.find_node(&id)?;
        if node.transform == transform {
          return Ok(None);
        }
        if node.locked {
          return Err(StageError::Locked(id));
        }
        transform.validate(&id)?;
        Edit::Transform {
          index,
          id,
          before: node.transform,
          after: transform,
        }
      },
      SceneCommand::SetCamera(camera) => {
        camera.validate()?;
        let index = self
          .document
          .camera_index(&camera.id)
          .unwrap_or(self.document.cameras().len());
        let maybe_before = self.document.cameras().get(index);
        if maybe_before == Some(&camera) {
          return Ok(None);
        }
        Edit::Camera(Box::new(EntryEdit::new(index, maybe_before.cloned(), Some(camera))))
      },
      SceneCommand::CreateRenderCamera(camera) => {
        camera.validate()?;
        if self.document.camera_index(&camera.id).is_some() {
          return Err(StageError::DuplicateCamera(camera.id));
        }
        Edit::CreateRenderCamera {
          index: self.document.cameras().len(),
          camera: Box::new(camera),
          maybe_previous: self.document.data().maybe_render_camera.clone(),
        }
      },
      SceneCommand::RemoveCamera { id } => {
        let index = self
          .document
          .camera_index(&id)
          .ok_or_else(|| StageError::UnknownCamera(id.clone()))?;
        if self.document.data().maybe_render_camera.as_deref() == Some(&id) {
          return Err(StageError::RenderCameraInUse(id));
        }
        let camera = self.document.cameras().get(index).ok_or(StageError::HistoryMismatch)?;
        Edit::Camera(Box::new(EntryEdit::new(index, Some(camera.clone()), None)))
      },
      SceneCommand::SetRenderCamera { maybe_id } => {
        let maybe_before = self.document.data().maybe_render_camera.clone();
        if maybe_before == maybe_id {
          return Ok(None);
        }
        if let Some(id) = &maybe_id
          && self.document.camera_index(id).is_none()
        {
          return Err(StageError::UnknownCamera(id.clone()));
        }
        Edit::RenderCamera {
          maybe_before,
          maybe_after: maybe_id,
        }
      },
    };
    Ok(Some(edit))
  }

  fn prepare_replacement(&self, node: StageNode) -> Result<Option<Edit>, StageError> {
    let (index, previous) = self.find_node(&node.id)?;
    if *previous == node {
      return Ok(None);
    }
    if previous.locked {
      let mut allowed = previous.clone();
      allowed.visible = node.visible;
      allowed.locked = node.locked;
      if node != allowed {
        return Err(StageError::Locked(node.id));
      }
    }
    self.document.validate_node_edit(&node)?;
    Ok(Some(Edit::Node(Box::new(EntryEdit::new(
      index,
      Some(previous.clone()),
      Some(node),
    )))))
  }

  fn apply(&mut self, edit: &Edit, forward: bool) -> Result<(), StageError> {
    match edit {
      Edit::Node(edit) => {
        let (maybe_old, maybe_new) = edit.states(forward);
        match (maybe_old, maybe_new) {
          (None, Some(node)) => self.document.insert_node(edit.index, node.clone())?,
          (Some(node), None) => self.document.remove_node(edit.index, &node.id)?,
          (Some(_), Some(node)) => self.document.replace_node(edit.index, node.clone())?,
          (None, None) => return Err(StageError::HistoryMismatch),
        }
      },
      Edit::Transform {
        index,
        id,
        before,
        after,
      } => {
        let transform = if forward { *after } else { *before };
        self.document.set_transform(*index, id, transform)?;
      },
      Edit::Camera(edit) => {
        let cameras = self.document.cameras_mut();
        let (maybe_old, maybe_new) = edit.states(forward);
        match (maybe_old, maybe_new) {
          (None, Some(camera)) if edit.index <= cameras.len() => cameras.insert(edit.index, camera.clone()),
          (Some(old), None) if cameras.get(edit.index) == Some(old) => {
            cameras.remove(edit.index);
          },
          (Some(old), Some(new)) => {
            let camera = cameras
              .get_mut(edit.index)
              .filter(|camera| *camera == old)
              .ok_or(StageError::HistoryMismatch)?;
            *camera = new.clone();
          },
          _ => return Err(StageError::HistoryMismatch),
        }
      },
      Edit::CreateRenderCamera { index, camera, maybe_previous } => {
        let render_camera = self.document.data().maybe_render_camera.as_deref();
        let cameras = self.document.cameras();
        if forward {
          if render_camera != maybe_previous.as_deref()
            || cameras.len() != *index
            || self.document.camera_index(&camera.id).is_some()
          {
            return Err(StageError::HistoryMismatch);
          }
          self.document.cameras_mut().push(camera.as_ref().clone());
          self.document.set_render_camera(Some(camera.id.clone()));
        } else {
          if render_camera != Some(camera.id.as_str()) || cameras.get(*index) != Some(camera.as_ref()) {
            return Err(StageError::HistoryMismatch);
          }
          self.document.cameras_mut().remove(*index);
          self.document.set_render_camera(maybe_previous.clone());
        }
      },
      Edit::RenderCamera {
        maybe_before,
        maybe_after,
      } => {
        let selected = if forward { maybe_after } else { maybe_before };
        self.document.set_render_camera(selected.clone());
      },
    }
    if let Some(id) = &self.session.maybe_selected_node
      && self.document.node(id).is_none()
    {
      self.session.maybe_selected_node = None;
    }
    Ok(())
  }

  fn replay(&mut self, redo: bool) -> Result<bool, StageError> {
    self.require_idle()?;
    let source = if redo { &mut self.redo } else { &mut self.undo };
    let Some(edit) = source.pop() else {
      return Ok(false);
    };
    let result = self.apply(&edit, redo);
    let destination = match (redo, result.is_ok()) {
      (true, true) | (false, false) => &mut self.undo,
      _ => &mut self.redo,
    };
    destination.push(edit);
    result.map(|()| true)
  }

  fn require_idle(&self) -> Result<(), StageError> {
    if self.session.maybe_drag_preview.is_some() {
      Err(StageError::GestureActive)
    } else {
      Ok(())
    }
  }

  fn find_node(&self, id: &str) -> Result<(usize, &StageNode), StageError> {
    let index = self
      .document
      .node_index(id)
      .ok_or_else(|| StageError::UnknownNode(id.into()))?;
    let node = self.document.nodes().get(index).ok_or(StageError::HistoryMismatch)?;
    Ok((index, node))
  }
}

impl<T> EntryEdit<T> {
  fn new(index: usize, maybe_before: Option<T>, maybe_after: Option<T>) -> Self {
    Self {
      index,
      maybe_before,
      maybe_after,
    }
  }

  fn states(&self, forward: bool) -> (Option<&T>, Option<&T>) {
    if forward {
      (self.maybe_before.as_ref(), self.maybe_after.as_ref())
    } else {
      (self.maybe_after.as_ref(), self.maybe_before.as_ref())
    }
  }
}
