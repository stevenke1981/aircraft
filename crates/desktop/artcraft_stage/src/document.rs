use std::collections::{HashMap, HashSet};

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use thiserror::Error;

/// Version of the native document envelope. The web scene version lives in its source JSON.
pub const STAGE_VERSION: u32 = 1;
const DEFAULT_FOCAL_LENGTH_MM: f64 = 35.0;

/// The persisted scene. Changes go through the editor so the graph stays valid.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(transparent)]
pub struct StageDocument {
  data: StageData,
  #[serde(skip)]
  node_indices: HashMap<String, usize>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StageData {
  pub version: u32,
  pub nodes: Vec<StageNode>,
  pub cameras: Vec<StageCamera>,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub camera_placeholders: Vec<StagePlaceholder>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub maybe_render_camera: Option<String>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub maybe_skybox: Option<Value>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub maybe_timeline: Option<Value>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub maybe_web_source: Option<Value>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct StageNode {
  pub id: String,
  pub name: String,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub maybe_parent: Option<String>,
  pub transform: Transform,
  pub visible: bool,
  pub locked: bool,
  pub material: StageMaterial,
  pub kind: NodeKind,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum NodeKind {
  Group,
  Primitive { shape: PrimitiveKind },
  Asset { reference: AssetReference },
  Placeholder { source: Value, reason: String },
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PrimitiveKind {
  Box,
  Cone,
  Cylinder,
  Sphere,
  Plane,
  Donut,
  PointLight,
  DirectionalLight,
}

/// An asset location recorded as data for the host to resolve.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AssetReference {
  MediaToken(String),
  LocalPath(String),
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct StageMaterial {
  #[serde(skip_serializing_if = "Option::is_none")]
  pub maybe_color: Option<MaterialColor>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub maybe_metalness: Option<f64>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub maybe_shininess: Option<f64>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub maybe_specular: Option<f64>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum MaterialColor {
  Text(String),
  Rgb(u32),
}

/// A document camera. The viewport camera belongs to the editing session.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct StageCamera {
  pub id: String,
  pub name: String,
  pub transform: Transform,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub maybe_focal_length_mm: Option<f64>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub maybe_look_at: Option<[f64; 3]>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub maybe_output: Option<CameraOutput>,
}

/// Pixel dimensions and framing aspect for a rendered still.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CameraOutput {
  pub width: u32,
  pub height: u32,
}

/// A camera entry retained from a web scene that the native camera model cannot represent.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct StagePlaceholder {
  pub entry: String,
  pub reason: String,
  pub source: Value,
}

/// Local translation in scene units, intrinsic XYZ Euler angles in radians, and unitless scale.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Transform {
  pub position: [f64; 3],
  pub rotation: [f64; 3],
  pub scale: [f64; 3],
}

#[derive(Debug, Error)]
pub enum StageError {
  #[error("Native scene version {0} is unsupported")]
  UnsupportedVersion(u32),
  #[error("A {0} ID must contain a non-whitespace character")]
  EmptyId(&'static str),
  #[error("Scene already contains node {0:?}")]
  DuplicateNode(String),
  #[error("Node {0:?} does not exist")]
  UnknownNode(String),
  #[error("Node {id:?} refers to missing parent {parent:?}")]
  MissingParent { id: String, parent: String },
  #[error("The parent links form a cycle at node {0:?}")]
  ParentCycle(String),
  #[error("Node {0:?} has children. Reparent or remove them first")]
  HasChildren(String),
  #[error("Node {0:?} is locked")]
  Locked(String),
  #[error("The transform for {0:?} contains a non-finite value")]
  NonFiniteTransform(String),
  #[error("The world point for node {0:?} is outside the representable range")]
  NonFinitePoint(String),
  #[error("The material for node {0:?} contains a non-finite value")]
  NonFiniteMaterial(String),
  #[error("Node {0:?} has an empty asset reference")]
  EmptyAssetReference(String),
  #[error("Scene already contains camera {0:?}")]
  DuplicateCamera(String),
  #[error("Camera {0:?} does not exist")]
  UnknownCamera(String),
  #[error("The focal length for camera {0:?} must be positive and finite")]
  InvalidFocalLength(String),
  #[error(
    "Output size {width}×{height} is outside the capture limits. Use positive dimensions up to {edge} px per edge and at most {pixels} pixels total",
    edge = CameraOutput::MAX_EDGE,
    pixels = CameraOutput::MAX_PIXELS
  )]
  InvalidCameraOutput { width: u32, height: u32 },
  #[error("Camera {0:?} is used for rendering. Choose another render camera or clear the selection first")]
  RenderCameraInUse(String),
  #[error("Finish or cancel the active transform gesture first")]
  GestureActive,
  #[error("Start a transform gesture first")]
  NoGesture,
  #[error("Scene history no longer matches the document")]
  HistoryMismatch,
}

impl StageDocument {
  pub fn new() -> Self {
    Self {
      data: StageData {
        version: STAGE_VERSION,
        ..StageData::default()
      },
      node_indices: HashMap::new(),
    }
  }

  pub fn from_parts(
    nodes: Vec<StageNode>,
    cameras: Vec<StageCamera>,
    maybe_render_camera: Option<String>,
  ) -> Result<Self, StageError> {
    Self::from_data(StageData {
      version: STAGE_VERSION,
      nodes,
      cameras,
      maybe_render_camera,
      ..StageData::default()
    })
  }

  pub fn from_json(json: &str) -> Result<Self, serde_json::Error> {
    serde_json::from_str(json)
  }

  pub(crate) fn from_data(data: StageData) -> Result<Self, StageError> {
    if data.version != STAGE_VERSION {
      return Err(StageError::UnsupportedVersion(data.version));
    }
    let node_indices = validate_graph(&data.nodes)?;
    let mut camera_ids = HashSet::with_capacity(data.cameras.len());
    for camera in &data.cameras {
      camera.validate()?;
      if !camera_ids.insert(camera.id.as_str()) {
        return Err(StageError::DuplicateCamera(camera.id.clone()));
      }
    }
    if let Some(id) = &data.maybe_render_camera
      && !camera_ids.contains(id.as_str())
    {
      return Err(StageError::UnknownCamera(id.clone()));
    }
    Ok(Self { data, node_indices })
  }

  pub fn to_json(&self) -> Result<String, serde_json::Error> {
    serde_json::to_string_pretty(self)
  }

  pub fn version(&self) -> u32 {
    self.data.version
  }

  pub fn nodes(&self) -> &[StageNode] {
    &self.data.nodes
  }

  pub fn node(&self, id: &str) -> Option<&StageNode> {
    self.node_index(id).and_then(|index| self.data.nodes.get(index))
  }

  pub fn cameras(&self) -> &[StageCamera] {
    &self.data.cameras
  }

  pub fn camera_placeholders(&self) -> &[StagePlaceholder] {
    &self.data.camera_placeholders
  }

  pub fn render_camera(&self) -> Option<&StageCamera> {
    let id = self.data.maybe_render_camera.as_deref()?;
    self.data.cameras.iter().find(|camera| camera.id == id)
  }

  pub fn skybox(&self) -> Option<&Value> {
    self.data.maybe_skybox.as_ref()
  }

  pub fn timeline(&self) -> Option<&Value> {
    self.data.maybe_timeline.as_ref()
  }

  /// Apply the node's local transform followed by the transforms of its ancestors.
  pub fn point_to_world(&self, id: &str, mut point: [f64; 3]) -> Result<[f64; 3], StageError> {
    let mut current = Some(id);
    while let Some(node_id) = current {
      let node = self
        .node(node_id)
        .ok_or_else(|| StageError::UnknownNode(node_id.to_owned()))?;
      point = node.transform.apply_to_point(point);
      if !point.into_iter().all(f64::is_finite) {
        return Err(StageError::NonFinitePoint(id.into()));
      }
      current = node.maybe_parent.as_deref();
    }
    Ok(point)
  }

  pub(crate) fn data(&self) -> &StageData {
    &self.data
  }

  pub(crate) fn node_index(&self, id: &str) -> Option<usize> {
    self.node_indices.get(id).copied()
  }

  pub(crate) fn camera_index(&self, id: &str) -> Option<usize> {
    self.data.cameras.iter().position(|camera| camera.id == id)
  }

  pub(crate) fn validate_node_edit(&self, node: &StageNode) -> Result<(), StageError> {
    node.validate()?;
    let mut maybe_parent = node.maybe_parent.as_deref();
    while let Some(parent) = maybe_parent {
      if parent == node.id {
        return Err(StageError::ParentCycle(node.id.clone()));
      }
      let ancestor = self.node(parent).ok_or_else(|| StageError::MissingParent {
        id: node.id.clone(),
        parent: parent.to_owned(),
      })?;
      maybe_parent = ancestor.maybe_parent.as_deref();
    }
    Ok(())
  }

  pub(crate) fn insert_node(&mut self, index: usize, node: StageNode) -> Result<(), StageError> {
    if index > self.data.nodes.len() || self.node_indices.contains_key(&node.id) {
      return Err(StageError::HistoryMismatch);
    }
    self.data.nodes.insert(index, node);
    self.refresh_indices(index);
    Ok(())
  }

  pub(crate) fn remove_node(&mut self, index: usize, id: &str) -> Result<(), StageError> {
    if self.node_index(id) != Some(index) {
      return Err(StageError::HistoryMismatch);
    }
    self.data.nodes.remove(index);
    self.node_indices.remove(id);
    self.refresh_indices(index);
    Ok(())
  }

  pub(crate) fn replace_node(&mut self, index: usize, node: StageNode) -> Result<(), StageError> {
    let slot = self
      .data
      .nodes
      .get_mut(index)
      .filter(|slot| slot.id == node.id)
      .ok_or(StageError::HistoryMismatch)?;
    *slot = node;
    Ok(())
  }

  pub(crate) fn set_transform(&mut self, index: usize, id: &str, transform: Transform) -> Result<(), StageError> {
    let node = self
      .data
      .nodes
      .get_mut(index)
      .filter(|node| node.id == id)
      .ok_or(StageError::HistoryMismatch)?;
    node.transform = transform;
    Ok(())
  }

  pub(crate) fn cameras_mut(&mut self) -> &mut Vec<StageCamera> {
    &mut self.data.cameras
  }

  pub(crate) fn set_render_camera(&mut self, maybe_id: Option<String>) {
    self.data.maybe_render_camera = maybe_id;
  }

  fn refresh_indices(&mut self, start: usize) {
    for (index, node) in self.data.nodes.iter().enumerate().skip(start) {
      if let Some(previous) = self.node_indices.get_mut(&node.id) {
        *previous = index;
      } else {
        self.node_indices.insert(node.id.clone(), index);
      }
    }
  }
}

impl Default for StageDocument {
  fn default() -> Self {
    Self::new()
  }
}

impl<'de> Deserialize<'de> for StageDocument {
  fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
    Self::from_data(StageData::deserialize(deserializer)?).map_err(D::Error::custom)
  }
}

impl StageNode {
  pub fn new(id: impl Into<String>, name: impl Into<String>, kind: NodeKind) -> Self {
    Self {
      id: id.into(),
      name: name.into(),
      maybe_parent: None,
      transform: Transform::default(),
      visible: true,
      locked: false,
      material: StageMaterial::default(),
      kind,
    }
  }

  fn validate(&self) -> Result<(), StageError> {
    validate_id(&self.id, "node")?;
    self.transform.validate(&self.id)?;
    let material = &self.material;
    if ![
      material.maybe_metalness,
      material.maybe_shininess,
      material.maybe_specular,
    ]
    .into_iter()
    .flatten()
    .all(f64::is_finite)
    {
      return Err(StageError::NonFiniteMaterial(self.id.clone()));
    }
    if let NodeKind::Asset {
      reference: AssetReference::MediaToken(reference) | AssetReference::LocalPath(reference),
    } = &self.kind
      && reference.trim().is_empty()
    {
      return Err(StageError::EmptyAssetReference(self.id.clone()));
    }
    Ok(())
  }
}

impl StageCamera {
  pub fn output(&self) -> CameraOutput {
    self.maybe_output.unwrap_or_default()
  }

  pub fn focal_length_mm(&self) -> f64 {
    self.maybe_focal_length_mm.unwrap_or(DEFAULT_FOCAL_LENGTH_MM)
  }

  pub(crate) fn validate(&self) -> Result<(), StageError> {
    validate_id(&self.id, "camera")?;
    self.transform.validate(&self.id)?;
    if self
      .maybe_look_at
      .is_some_and(|target| !target.into_iter().all(f64::is_finite))
    {
      return Err(StageError::NonFiniteTransform(self.id.clone()));
    }
    if self
      .maybe_focal_length_mm
      .is_some_and(|length| !length.is_finite() || length <= 0.0)
    {
      return Err(StageError::InvalidFocalLength(self.id.clone()));
    }
    let output = self.output();
    CameraOutput::new(output.width, output.height)?;
    Ok(())
  }
}

impl CameraOutput {
  pub const MAX_EDGE: u32 = 4096;
  pub const MAX_PIXELS: u64 = 4096 * 2304;

  pub fn new(width: u32, height: u32) -> Result<Self, StageError> {
    if width == 0 || height == 0 || width.max(height) > Self::MAX_EDGE
      || u64::from(width) * u64::from(height) > Self::MAX_PIXELS
    {
      return Err(StageError::InvalidCameraOutput { width, height });
    }
    Ok(Self { width, height })
  }

  pub fn aspect(self) -> f32 {
    self.width as f32 / self.height as f32
  }
}

impl Default for CameraOutput {
  fn default() -> Self {
    Self { width: 1440, height: 900 }
  }
}

impl Transform {
  pub(crate) fn validate(self, id: &str) -> Result<(), StageError> {
    if self
      .position
      .into_iter()
      .chain(self.rotation)
      .chain(self.scale)
      .all(f64::is_finite)
    {
      Ok(())
    } else {
      Err(StageError::NonFiniteTransform(id.into()))
    }
  }

  fn apply_to_point(self, [x, y, z]: [f64; 3]) -> [f64; 3] {
    let [rx, ry, rz] = self.rotation;
    let (sin_x, cos_x) = rx.sin_cos();
    let (sin_y, cos_y) = ry.sin_cos();
    let (sin_z, cos_z) = rz.sin_cos();
    let [x, y, z] = [x * self.scale[0], y * self.scale[1], z * self.scale[2]];
    // T * Rx * Ry * Rz * S applies the rightmost operator to the point first.
    let (x, y) = (cos_z * x - sin_z * y, sin_z * x + cos_z * y);
    let (x, z) = (cos_y * x + sin_y * z, -sin_y * x + cos_y * z);
    let (y, z) = (cos_x * y - sin_x * z, sin_x * y + cos_x * z);
    [x + self.position[0], y + self.position[1], z + self.position[2]]
  }
}

impl Default for Transform {
  fn default() -> Self {
    Self {
      position: [0.0; 3],
      rotation: [0.0; 3],
      scale: [1.0; 3],
    }
  }
}

fn validate_graph(nodes: &[StageNode]) -> Result<HashMap<String, usize>, StageError> {
  let mut indices = HashMap::with_capacity(nodes.len());
  for (index, node) in nodes.iter().enumerate() {
    node.validate()?;
    if indices.insert(node.id.clone(), index).is_some() {
      return Err(StageError::DuplicateNode(node.id.clone()));
    }
  }
  // Each node has at most one parent. Memoize finished walks to validate long chains iteratively.
  let mut walks = vec![0; nodes.len()];
  for (origin, _) in nodes.iter().enumerate() {
    let walk = origin + 1;
    let mut current = Some(origin);
    while let Some(index) = current {
      match walks[index] {
        0 => {},
        seen if seen == walk => return Err(StageError::ParentCycle(nodes[index].id.clone())),
        _ => break,
      }
      walks[index] = walk;
      let node = &nodes[index];
      current = match &node.maybe_parent {
        Some(parent) => Some(*indices.get(parent).ok_or_else(|| StageError::MissingParent {
          id: node.id.clone(),
          parent: parent.clone(),
        })?),
        None => None,
      };
    }
  }
  Ok(indices)
}

fn validate_id(id: &str, kind: &'static str) -> Result<(), StageError> {
  if id.trim().is_empty() {
    Err(StageError::EmptyId(kind))
  } else {
    Ok(())
  }
}
