//! Offline compatibility with the Web Stage `SaveManager` format.
//!
//! The original JSON is retained in the document. Web export starts from that
//! source and patches the fields that this crate can round-trip, including in
//! legacy saves. A report identifies edits that need the native format.

use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::fmt::{self, Display, Formatter};
use std::mem::discriminant;

use serde_json::{Map, Value};

use crate::document::{
  AssetReference, MaterialColor, NodeKind, PrimitiveKind, StageCamera, StageData, StageDocument, StageError,
  StageMaterial, StageNode, StagePlaceholder, Transform, STAGE_VERSION,
};

const AXES: [&str; 3] = ["x", "y", "z"];
const LATEST_WEB_VERSION: f64 = 2.0;

#[derive(Debug)]
pub enum WebSceneError {
  Json(serde_json::Error),
  InvalidScene { entry: String, reason: String },
  Document(StageError),
  WouldLoseData(Vec<SaveIssue>),
}

/// An affected entry, its ID or JSON path, and the reason export was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SaveIssue {
  pub entry: String,
  pub reason: String,
}

impl Display for WebSceneError {
  fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
    match self {
      Self::Json(error) => write!(formatter, "Invalid Web Stage JSON: {error}"),
      Self::InvalidScene { entry, reason } => write!(formatter, "{entry}: {reason}"),
      Self::Document(error) => write!(formatter, "Invalid Stage document: {error}"),
      Self::WouldLoseData(issues) => {
        write!(
          formatter,
          "Web Stage export would lose data. Save as a native document."
        )?;
        for issue in issues {
          write!(formatter, "\n{}: {}", issue.entry, issue.reason)?;
        }
        Ok(())
      },
    }
  }
}

impl Error for WebSceneError {
  fn source(&self) -> Option<&(dyn Error + 'static)> {
    match self {
      Self::Json(error) => Some(error),
      Self::Document(error) => Some(error),
      _ => None,
    }
  }
}

struct Projection {
  data: StageData,
  camera_indices: Vec<usize>,
}

/// Read a Web Stage save without resolving asset references or fetching media.
pub fn read_web_scene(input: &str) -> Result<StageDocument, WebSceneError> {
  let source = serde_json::from_str(input).map_err(WebSceneError::Json)?;
  let mut projection = project(&source)?;
  projection.data.maybe_web_source = Some(source);
  StageDocument::from_data(projection.data).map_err(WebSceneError::Document)
}

/// Export an imported save with supported in-place edits. Source-free native
/// documents, hierarchy, and edits to opaque records require the native format.
pub fn write_web_scene(document: &StageDocument) -> Result<String, WebSceneError> {
  let current = document.data();
  let Some(source) = &current.maybe_web_source else {
    return Err(WebSceneError::WouldLoseData(vec![SaveIssue {
      entry: "/".into(),
      reason: "This document has no imported Web Stage source.".into(),
    }]));
  };
  let original = project(source)?;
  let previous = &original.data;
  if current.nodes == previous.nodes
    && current.cameras == previous.cameras
    && current.camera_placeholders == previous.camera_placeholders
    && current.maybe_render_camera == previous.maybe_render_camera
    && current.maybe_skybox == previous.maybe_skybox
    && current.maybe_timeline == previous.maybe_timeline
  {
    return serde_json::to_string(source).map_err(WebSceneError::Json);
  }
  let mut updated = source.clone();
  let mut issues = Vec::new();
  patch_nodes(source, &mut updated, &original.data.nodes, &current.nodes, &mut issues)?;
  patch_cameras(&mut updated, &original, current, &mut issues)?;
  check_camera_placeholders(&previous.camera_placeholders, &current.camera_placeholders, &mut issues);

  if current.maybe_skybox != original.data.maybe_skybox {
    issue(
      &mut issues,
      "/skybox",
      "Skybox edits are not supported by the Web Stage writer.",
    );
  }
  if current.maybe_timeline != original.data.maybe_timeline {
    issue(
      &mut issues,
      "/timeline",
      "Timeline edits are not supported by the Web Stage writer.",
    );
  }
  if !issues.is_empty() {
    return Err(WebSceneError::WouldLoseData(issues));
  }
  serde_json::to_string(&updated).map_err(WebSceneError::Json)
}

fn project(source: &Value) -> Result<Projection, WebSceneError> {
  let root = source
    .as_object()
    .ok_or_else(|| invalid("/", "Expected a saved scene object."))?;
  let scene = root
    .get("scene")
    .and_then(Value::as_array)
    .ok_or_else(|| invalid("/scene", "Expected the saved object list."))?;
  let known_version = supported_version(root.get("version"));
  let node_ids = count_ids(scene, "object_uuid");
  let mut nodes = Vec::with_capacity(scene.len());
  for (index, raw) in scene.iter().enumerate() {
    let stable_id = text(raw, "object_uuid").filter(|id| node_ids.get(id) == Some(&1));
    let id = match stable_id {
      Some(id) => id.to_owned(),
      None => fallback_id(index, &node_ids),
    };
    nodes.push(read_node(raw, id, index, known_version, stable_id.is_some())?);
  }

  let mut data = StageData {
    version: STAGE_VERSION,
    nodes,
    maybe_skybox: root.get("skybox").filter(|value| !value.is_null()).cloned(),
    maybe_timeline: root
      .get("timeline")
      .filter(|value| !value.is_null() && value.as_str() != Some(""))
      .cloned(),
    ..StageData::default()
  };
  let camera_indices = project_cameras(root.get("cameras"), known_version, &mut data);
  Ok(Projection { data, camera_indices })
}

fn read_node(
  raw: &Value,
  id: String,
  index: usize,
  known_version: bool,
  has_stable_id: bool,
) -> Result<StageNode, WebSceneError> {
  let name = raw["object_name"]
    .as_str()
    .or_else(|| text(raw, "object_user_data_name"))
    .map(str::to_owned)
    .unwrap_or_else(|| format!("Web object {}", index + 1));
  let known_version = known_version && supported_version(raw.get("version"));
  let kind = read_node_kind(raw, known_version, has_stable_id);
  let maybe_transform = if known_version {
    let parsed = read_transform(raw, &format!("/scene/{index}"), true);
    if kind.is_ok() { parsed? } else { parsed.ok().flatten() }
  } else {
    None
  };
  let kind = match (kind, maybe_transform) {
    (Ok(kind), Some(_)) => kind,
    (Ok(_), None) => placeholder(raw, "Unsupported Web Stage transform representation."),
    (Err(reason), _) => placeholder(raw, reason),
  };

  let maybe_color = match raw.get("color") {
    Some(Value::String(color)) => Some(MaterialColor::Text(color.clone())),
    Some(Value::Number(color)) => color
      .as_f64()
      .filter(|value| (0.0..=16_777_215.0).contains(value) && value.fract() == 0.0)
      .map(|value| MaterialColor::Rgb(value as u32)),
    _ => None,
  };
  Ok(StageNode {
    id,
    name,
    maybe_parent: None,
    transform: maybe_transform.unwrap_or_default(),
    visible: raw["visible"].as_bool().unwrap_or(true),
    locked: raw["locked"].as_bool().unwrap_or(false),
    material: StageMaterial {
      maybe_color,
      maybe_metalness: raw["metalness"].as_f64(),
      maybe_shininess: raw["shininess"].as_f64(),
      maybe_specular: raw["specular"].as_f64(),
    },
    kind,
  })
}

fn read_node_kind(raw: &Value, known_version: bool, has_stable_id: bool) -> Result<NodeKind, &'static str> {
  if !known_version {
    return Err("Unsupported Web Stage version.");
  }
  if !has_stable_id {
    return Err("Missing or duplicate Web Stage object UUID.");
  }
  if raw["user_data"]["__bbox_internal"] == true {
    return Err("Internal Web Stage bounding box helper.");
  }
  if raw["object_name"] == "::CAM::" {
    return Err("Internal Web Stage camera frustum.");
  }
  match raw["media_file_token"].as_str() {
    Some("Parim") => {
      let key = raw["user_data"]
        .get("shapeKey")
        .filter(|value| !value.is_null())
        .unwrap_or(&raw["object_name"]);
      key
        .as_str()
        .and_then(primitive_kind)
        .map(|shape| NodeKind::Primitive { shape })
        .ok_or("Unsupported Web Stage primitive.")
    },
    Some("DirectionalLight") => Ok(NodeKind::Primitive {
      shape: PrimitiveKind::DirectionalLight,
    }),
    Some(token) if token.starts_with("m_") && token.len() > 2 => Ok(NodeKind::Asset {
      reference: AssetReference::MediaToken(token.into()),
    }),
    _ => Err("Unsupported Web Stage object type."),
  }
}

fn project_cameras(source: Option<&Value>, known_version: bool, data: &mut StageData) -> Vec<usize> {
  let mut indices = Vec::new();
  let Some(source) = source.filter(|value| !value.is_null()) else {
    return indices;
  };
  let Some(entries) = source.as_array() else {
    data.camera_placeholders.push(StagePlaceholder {
      entry: "/cameras".into(),
      source: source.clone(),
      reason: "The saved cameras field uses an unsupported representation.".into(),
    });
    return indices;
  };
  let camera_ids = count_ids(entries, "id");
  let mut saw_non_main = false;
  for (index, raw) in entries.iter().enumerate() {
    let is_main = raw["id"] == "main";
    // The web render frustum uses the first non-main slot, even when its
    // record cannot be edited. Main and selectedCameraId are viewport state.
    let is_render_slot = !is_main && !saw_non_main;
    saw_non_main |= !is_main;
    if !known_version && is_main {
      continue;
    }
    let parsed = if known_version {
      read_camera(raw, index, &camera_ids)
    } else {
      Err(invalid(format!("/cameras/{index}"), "Unsupported Web Stage version."))
    };
    match parsed {
      Ok(camera) if !is_main => {
        if is_render_slot {
          data.maybe_render_camera = Some(camera.id.clone());
        }
        data.cameras.push(camera);
        indices.push(index);
      },
      Ok(_) => {},
      Err(error) => {
        let id = text(raw, "id");
        let name = text(raw, "label");
        let entry = match (name, id) {
          (Some(name), Some(id)) => entry_label(name, id, "cameras", index),
          (Some(label), None) | (None, Some(label)) => format!("{label} at /cameras/{index}"),
          (None, None) => format!("/cameras/{index}"),
        };
        data.camera_placeholders.push(StagePlaceholder {
          entry,
          source: raw.clone(),
          reason: error.to_string(),
        });
      },
    }
  }
  indices
}

fn read_camera(raw: &Value, index: usize, camera_ids: &HashMap<&str, usize>) -> Result<StageCamera, WebSceneError> {
  let path = format!("/cameras/{index}");
  let id = text(raw, "id")
    .filter(|id| camera_ids.get(id) == Some(&1))
    .ok_or_else(|| invalid(format!("{path}/id"), "Missing or duplicate Web Stage camera ID."))?;
  let transform =
    read_transform(raw, &path, false)?.ok_or_else(|| invalid(&path, "Unsupported Web Stage camera transform."))?;
  let focal_length = raw["focalLength"]
    .as_f64()
    .filter(|length| length.is_finite() && *length > 0.0)
    .ok_or_else(|| {
      invalid(
        format!("{path}/focalLength"),
        "Expected a positive finite focal length.",
      )
    })?;
  let look_at = read_vector(raw, "lookAt", &path)?
    .ok_or_else(|| invalid(format!("{path}/lookAt"), "Expected the Web Stage look-at vector."))?;
  let name = raw["label"]
    .as_str()
    .ok_or_else(|| invalid(format!("{path}/label"), "Expected the Web Stage camera label."))?;
  Ok(StageCamera {
    id: id.into(),
    name: name.into(),
    transform,
    maybe_focal_length_mm: Some(focal_length),
    maybe_look_at: Some(look_at),
    maybe_output: None,
  })
}

fn read_transform(raw: &Value, path: &str, object_scale: bool) -> Result<Option<Transform>, WebSceneError> {
  let position = read_vector(raw, "position", path)?;
  let rotation = read_vector(raw, "rotation", path)?;
  let scale = if object_scale {
    read_vector(raw, "scale", path)?
  } else {
    Some([1.0; 3])
  };
  for order in ["order", "_order"] {
    if raw["rotation"].get(order).is_some_and(|value| value != "XYZ") {
      return Ok(None);
    }
  }
  match (position, rotation, scale) {
    (Some(position), Some(rotation), Some(scale)) => Ok(Some(Transform {
      position,
      rotation,
      scale,
    })),
    _ => Ok(None),
  }
}

fn read_vector(raw: &Value, key: &str, path: &str) -> Result<Option<[f64; 3]>, WebSceneError> {
  let Some(vector) = raw[key]
    .as_object()
    .filter(|vector| AXES.iter().any(|axis| vector.contains_key(*axis)))
  else {
    return Ok(None);
  };
  let mut coordinates = [0.0; 3];
  for (index, axis) in AXES.iter().enumerate() {
    coordinates[index] = vector
      .get(*axis)
      .and_then(Value::as_f64)
      .filter(|value| value.is_finite())
      .ok_or_else(|| invalid(format!("{path}/{key}/{axis}"), "Expected a finite number."))?;
  }
  Ok(Some(coordinates))
}

fn patch_nodes(
  source: &Value,
  updated: &mut Value,
  original: &[StageNode],
  current: &[StageNode],
  issues: &mut Vec<SaveIssue>,
) -> Result<(), WebSceneError> {
  let entries = updated
    .get_mut("scene")
    .and_then(Value::as_array_mut)
    .ok_or_else(|| invalid("/scene", "Expected the saved object list."))?;
  let current_by_id: HashMap<_, _> = current.iter().map(|node| (node.id.as_str(), node)).collect();
  let mut unmatched: HashSet<_> = current_by_id.keys().copied().collect();
  let timeline_targets: HashSet<_> = ["tracks", "clipLanes"]
    .into_iter()
    .flat_map(|key| source["timeline"][key].as_array().into_iter().flatten())
    .filter_map(|entry| entry["objectUuid"].as_str())
    .collect();
  let keyed_targets: HashSet<_> = source["timeline"]["tracks"]
    .as_array()
    .into_iter()
    .flatten()
    .filter(|track| {
      track["keyframes"]
        .as_array()
        .is_some_and(|keyframes| !keyframes.is_empty())
    })
    .filter_map(|track| track["objectUuid"].as_str())
    .collect();
  let clip_targets: HashSet<_> = source["timeline"]["clipLanes"]
    .as_array()
    .into_iter()
    .flatten()
    .filter_map(|lane| lane["objectUuid"].as_str())
    .collect();
  for (index, (before, raw)) in original.iter().zip(entries).enumerate() {
    if let Some(after) = current_by_id.get(before.id.as_str()) {
      unmatched.remove(before.id.as_str());
      if before != *after {
        patch_node(
          raw,
          before,
          after,
          keyed_targets.contains(before.id.as_str()),
          clip_targets.contains(before.id.as_str()),
          &entry_label(&before.name, &before.id, "scene", index),
          issues,
        );
      }
    } else {
      let reason = if timeline_targets.contains(before.id.as_str()) {
        "Removing this object would leave a track or clip lane without its timeline target."
      } else if matches!(&before.kind, NodeKind::Placeholder { .. }) {
        "Removing this placeholder would drop its original Web Stage record."
      } else {
        "Removing this object would discard its saved record and any unmodeled references."
      };
      issue(issues, entry_label(&before.name, &before.id, "scene", index), reason);
    }
  }
  for node in current.iter().filter(|node| unmatched.contains(node.id.as_str())) {
    issue(
      issues,
      format!("{} ({}) at /scene", node.name, node.id),
      "New objects need a Web Stage record.",
    );
  }
  if current.len() == original.len()
    && unmatched.is_empty()
    && !current
      .iter()
      .map(|node| &node.id)
      .eq(original.iter().map(|node| &node.id))
  {
    issue(issues, "/scene", "Reordering the saved object list is unsupported.");
  }
  Ok(())
}

fn patch_node(
  raw: &mut Value,
  before: &StageNode,
  after: &StageNode,
  has_keyframes: bool,
  has_animation_clip: bool,
  entry: &str,
  issues: &mut Vec<SaveIssue>,
) {
  if matches!(&before.kind, NodeKind::Placeholder { .. }) {
    issue(
      issues,
      entry,
      "Edits to this placeholder cannot preserve its original Web Stage record.",
    );
    return;
  }
  if before.kind != after.kind {
    issue(
      issues,
      entry,
      "Changing the object type or asset would invalidate its Web Stage record.",
    );
  }
  if before.maybe_parent != after.maybe_parent {
    issue(issues, entry, "The Web Stage object list has no parent links.");
  }
  let Some(object) = raw.as_object_mut() else {
    issue(
      issues,
      entry,
      "The original Web Stage object is missing its editable record.",
    );
    return;
  };
  if before.transform != after.transform {
    if has_keyframes {
      issue(
        issues,
        entry,
        "Web Stage reapplies this object's timeline keyframes when opening the save.",
      );
    } else if has_animation_clip {
      issue(
        issues,
        entry,
        "The animation clip may drive this object's root transform.",
      );
    } else {
      patch_vector(object, "position", before.transform.position, after.transform.position);
      patch_vector(object, "rotation", before.transform.rotation, after.transform.rotation);
      patch_vector(object, "scale", before.transform.scale, after.transform.scale);
    }
  }
  if before.name != after.name {
    if has_animation_clip {
      issue(issues, entry, "The animation clip may bind to this object's name.");
    } else if after.name == "::CAM::" {
      issue(
        issues,
        entry,
        "The web editor reserves that name for its camera frustum.",
      );
    } else if object.get("media_file_token").is_some_and(|token| token == "Parim")
      && object
        .get("user_data")
        .and_then(|data| data.get("shapeKey"))
        .is_none_or(Value::is_null)
    {
      issue(
        issues,
        entry,
        "This legacy primitive uses its object name to identify its geometry.",
      );
    } else {
      patch_field(
        object,
        "object_name",
        Some(Value::from(before.name.as_str())),
        Some(Value::from(after.name.as_str())),
        entry,
        issues,
      );
    }
  }
  patch_field(
    object,
    "visible",
    Some(Value::from(before.visible)),
    Some(Value::from(after.visible)),
    entry,
    issues,
  );
  patch_field(
    object,
    "locked",
    Some(Value::from(before.locked)),
    Some(Value::from(after.locked)),
    entry,
    issues,
  );
  if matches!(&after.material.maybe_color, Some(MaterialColor::Rgb(color)) if *color > 0xff_ffff) {
    issue(issues, entry, "The Web Stage color must fit in 24-bit RGB.");
  } else {
    patch_field(
      object,
      "color",
      before.material.maybe_color.as_ref().map(color_value),
      after.material.maybe_color.as_ref().map(color_value),
      entry,
      issues,
    );
  }
  for (key, original, current) in [
    (
      "metalness",
      before.material.maybe_metalness,
      after.material.maybe_metalness,
    ),
    (
      "shininess",
      before.material.maybe_shininess,
      after.material.maybe_shininess,
    ),
    (
      "specular",
      before.material.maybe_specular,
      after.material.maybe_specular,
    ),
  ] {
    patch_field(
      object,
      key,
      original.map(Value::from),
      current.map(Value::from),
      entry,
      issues,
    );
  }
}

fn patch_cameras(
  updated: &mut Value,
  original: &Projection,
  current: &StageData,
  issues: &mut Vec<SaveIssue>,
) -> Result<(), WebSceneError> {
  if original.data.maybe_render_camera != current.maybe_render_camera {
    let id = current
      .maybe_render_camera
      .as_deref()
      .or(original.data.maybe_render_camera.as_deref());
    let entry = id.map_or_else(|| "/cameras".into(), |id| format!("{id} at /cameras"));
    issue(
      issues,
      entry,
      "The web render camera is determined by the first non-main camera slot.",
    );
  }
  let current_by_id: HashMap<_, _> = current
    .cameras
    .iter()
    .map(|camera| (camera.id.as_str(), camera))
    .collect();
  let mut unmatched: HashSet<_> = current_by_id.keys().copied().collect();
  for (before, &index) in original.data.cameras.iter().zip(&original.camera_indices) {
    if let Some(after) = current_by_id.get(before.id.as_str()) {
      unmatched.remove(before.id.as_str());
      if before != *after {
        let raw = updated
          .get_mut("cameras")
          .and_then(|cameras| cameras.get_mut(index))
          .and_then(Value::as_object_mut)
          .ok_or_else(|| invalid(format!("/cameras/{index}"), "Expected a camera record."))?;
        patch_camera(
          raw,
          before,
          after,
          &entry_label(&before.name, &before.id, "cameras", index),
          issues,
        );
      }
    } else {
      issue(
        issues,
        entry_label(&before.name, &before.id, "cameras", index),
        "Removing this camera could change the web render or selected camera slot.",
      );
    }
  }
  for camera in current
    .cameras
    .iter()
    .filter(|camera| unmatched.contains(camera.id.as_str()))
  {
    issue(
      issues,
      format!("{} ({}) at /cameras", camera.name, camera.id),
      "New cameras need a Web Stage record.",
    );
  }
  if current.cameras.len() == original.data.cameras.len()
    && unmatched.is_empty()
    && !current
      .cameras
      .iter()
      .map(|camera| &camera.id)
      .eq(original.data.cameras.iter().map(|camera| &camera.id))
  {
    issue(issues, "/cameras", "Reordering the saved camera slots is unsupported.");
  }
  Ok(())
}

fn check_camera_placeholders(
  original: &[StagePlaceholder],
  current: &[StagePlaceholder],
  issues: &mut Vec<SaveIssue>,
) {
  let mut reported = HashSet::new();
  for index in 0..original.len().max(current.len()) {
    let before = original.get(index);
    let after = current.get(index);
    if before != after {
      for placeholder in before.into_iter().chain(after) {
        if reported.insert(placeholder.entry.as_str()) {
          issue(
            issues,
            &placeholder.entry,
            "This opaque camera needs to retain its original Web Stage record.",
          );
        }
      }
    }
  }
}

fn patch_camera(
  object: &mut Map<String, Value>,
  before: &StageCamera,
  after: &StageCamera,
  entry: &str,
  issues: &mut Vec<SaveIssue>,
) {
  if before.transform.scale != after.transform.scale {
    issue(issues, entry, "The Web Stage camera format has no scale.");
  }
  if before.maybe_output != after.maybe_output {
    issue(issues, entry, "Custom camera output dimensions require the native Stage format.");
  }
  patch_vector(object, "position", before.transform.position, after.transform.position);
  patch_vector(object, "rotation", before.transform.rotation, after.transform.rotation);
  patch_field(
    object,
    "label",
    Some(Value::from(before.name.as_str())),
    Some(Value::from(after.name.as_str())),
    entry,
    issues,
  );
  if before.maybe_focal_length_mm.is_some() && after.maybe_focal_length_mm.is_none() {
    issue(issues, entry, "The web camera requires a focal length.");
  } else {
    patch_field(
      object,
      "focalLength",
      before.maybe_focal_length_mm.map(Value::from),
      after.maybe_focal_length_mm.map(Value::from),
      entry,
      issues,
    );
  }
  if let (Some(original), Some(current)) = (before.maybe_look_at, after.maybe_look_at) {
    patch_vector(object, "lookAt", original, current);
  } else {
    issue(issues, entry, "The web camera requires a look-at vector.");
  }
}

fn patch_vector(object: &mut Map<String, Value>, field: &str, before: [f64; 3], after: [f64; 3]) {
  if let Some(vector) = object.get_mut(field).and_then(Value::as_object_mut) {
    for (index, axis) in AXES.iter().enumerate() {
      if before[index] != after[index] {
        vector.insert((*axis).into(), Value::from(after[index]));
      }
    }
  }
}

fn patch_field(
  object: &mut Map<String, Value>,
  field: &str,
  before: Option<Value>,
  after: Option<Value>,
  entry: &str,
  issues: &mut Vec<SaveIssue>,
) {
  if before == after {
    return;
  }
  let opaque = object.get(field).is_some_and(|raw| {
    !raw.is_null()
      && before
        .as_ref()
        .is_none_or(|value| discriminant(value) != discriminant(raw))
  });
  if opaque {
    issue(
      issues,
      entry,
      format!("Editing {field} would replace an unsupported saved value."),
    );
  } else if let Some(value) = after {
    object.insert(field.into(), value);
  } else {
    object.remove(field);
  }
}

fn count_ids<'a>(entries: &'a [Value], key: &str) -> HashMap<&'a str, usize> {
  let mut counts = HashMap::new();
  for id in entries.iter().filter_map(|entry| text(entry, key)) {
    *counts.entry(id).or_insert(0) += 1;
  }
  counts
}

fn fallback_id(index: usize, ids: &HashMap<&str, usize>) -> String {
  let mut id = format!("web-object-{index}");
  while ids.contains_key(id.as_str()) {
    id.push('_');
  }
  id
}

fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
  value
    .get(key)
    .and_then(Value::as_str)
    .filter(|text| !text.trim().is_empty())
}

fn supported_version(version: Option<&Value>) -> bool {
  version.is_none_or(|value| {
    value
      .as_f64()
      .is_some_and(|number| (0.0..=LATEST_WEB_VERSION).contains(&number))
  })
}

fn primitive_kind(key: &str) -> Option<PrimitiveKind> {
  match key {
    "Box" => Some(PrimitiveKind::Box),
    "Cone" => Some(PrimitiveKind::Cone),
    "Cylinder" => Some(PrimitiveKind::Cylinder),
    "Sphere" => Some(PrimitiveKind::Sphere),
    "Donut" => Some(PrimitiveKind::Donut),
    "PointLight" => Some(PrimitiveKind::PointLight),
    _ => None,
  }
}

fn placeholder(raw: &Value, reason: &str) -> NodeKind {
  NodeKind::Placeholder {
    source: raw.clone(),
    reason: reason.into(),
  }
}

fn color_value(color: &MaterialColor) -> Value {
  match color {
    MaterialColor::Text(color) => Value::from(color.as_str()),
    MaterialColor::Rgb(color) => Value::from(*color),
  }
}

fn entry_label(name: &str, id: &str, list: &str, index: usize) -> String {
  format!("{name} ({id}) at /{list}/{index}")
}

fn invalid(entry: impl Into<String>, reason: &str) -> WebSceneError {
  WebSceneError::InvalidScene {
    entry: entry.into(),
    reason: reason.into(),
  }
}

fn issue(issues: &mut Vec<SaveIssue>, entry: impl Into<String>, reason: impl Into<String>) {
  issues.push(SaveIssue {
    entry: entry.into(),
    reason: reason.into(),
  });
}

#[cfg(test)]
mod tests {
  use serde_json::json;

  use super::*;
  use crate::{SceneCommand, SceneEditor};

  #[test]
  fn an_opaque_first_camera_does_not_promote_a_later_camera() {
    let mut opaque = camera("odd", "Incomplete camera");
    opaque["focalLength"] = Value::Null;
    let source = json!({
      "scene": [],
      "cameras": [
        camera("main", "Viewport"), opaque.clone(), camera("later", "Usable camera")
      ],
      "selectedCameraId": "later",
      "skybox": null,
      "timeline": null
    });
    let document = read_web_scene(&source.to_string()).unwrap();
    assert!(document.render_camera().is_none());
    assert_eq!(document.cameras()[0].id, "later");
    let [preserved] = document.camera_placeholders() else {
      panic!("expected the single malformed camera");
    };
    assert_eq!(preserved.source, opaque);
    assert!(preserved.reason.contains("/cameras/1/focalLength"));
    let reloaded = StageDocument::from_json(&document.to_json().unwrap()).unwrap();
    assert_eq!(export_web(&reloaded), source);

    let mut edited = reloaded.data().clone();
    edited.camera_placeholders.clear();
    let edited = StageDocument::from_data(edited).unwrap();
    assert!(
      matches!(write_web_scene(&edited), Err(WebSceneError::WouldLoseData(issues))
      if issues.iter().any(|issue| issue.entry.contains("Incomplete camera") && issue.entry.contains("/cameras/1")))
    );
  }

  #[test]
  fn a_future_format_is_preserved_but_cannot_be_edited_as_the_current_format() {
    let source = json!({"version": LATEST_WEB_VERSION + 1.0, "scene": [cube(true)]});
    let mut editor = SceneEditor::new(read_web_scene(&source.to_string()).unwrap());
    let node = editor.document().node("example-cube").unwrap();
    assert!(matches!(&node.kind, NodeKind::Placeholder { source: raw, .. } if *raw == source["scene"][0]));
    assert_eq!(export_web(editor.document()), source);
    let mut replacement = node.clone();
    replacement.transform.position[0] += 1.0;
    editor.execute(SceneCommand::ReplaceNode(replacement)).unwrap();
    assert!(
      matches!(write_web_scene(editor.document()), Err(WebSceneError::WouldLoseData(issues))
      if issues.iter().any(|issue| issue.entry.contains("example-cube")))
    );
  }

  #[test]
  fn malformed_coordinates_report_the_original_json_path() {
    let mut object = cube(true);
    object["position"]["x"] = Value::Null;
    let input = json!({"scene": [object]}).to_string();
    assert!(
      matches!(read_web_scene(&input), Err(WebSceneError::InvalidScene { entry, .. })
      if entry == "/scene/0/position/x")
    );
  }

  #[test]
  fn an_opaque_node_keeps_partial_coordinates_and_a_duplicate_keeps_its_raw_entry() {
    let mut opaque = cube(true);
    opaque["object_uuid"] = "future-fog".into();
    opaque["media_file_token"] = "FutureFog".into();
    opaque["position"] = json!({"x": 42});
    let mut duplicate = cube(true);
    duplicate["position"] = json!({"x": 1});
    let mut other_duplicate = cube(true);
    other_duplicate["position"]["y"] = Value::from(2);
    let source = json!({"scene": [opaque.clone(), duplicate.clone(), other_duplicate]});
    let document = read_web_scene(&source.to_string()).unwrap();
    let fog = document.node("future-fog").unwrap();
    assert!(matches!(&fog.kind, NodeKind::Placeholder { source, .. } if *source == opaque));
    assert_eq!(fog.transform, Transform::default());
    let partial_duplicate = &document.nodes()[1];
    assert!(matches!(&partial_duplicate.kind, NodeKind::Placeholder { source, .. } if *source == duplicate));
    assert_ne!(partial_duplicate.id, document.nodes()[2].id);
    assert!(document.nodes()[2].transform.position[1] > partial_duplicate.transform.position[1]);
    assert_eq!(export_web(&document), source);
  }

  #[test]
  fn timeline_keyframes_prevent_an_in_place_pose_edit() {
    let source = json!({
      "scene": [cube(true)],
      "timeline": {
        "duration": 10,
        "fps": 30,
        "tracks": [{"objectUuid": "example-cube", "keyframes": [{
          "id": "object-pose",
          "time": 0,
          "transform": {
            "position": {"x": 1, "y": 0, "z": 0},
            "rotation": {"x": 0, "y": 0, "z": 0},
            "scale": {"x": 1, "y": 1, "z": 1}
          },
          "easing": {"p1x": 0.42, "p1y": 0, "p2x": 0.58, "p2y": 1}
        }]}],
        "clipLanes": []
      }
    });
    let mut editor = SceneEditor::new(read_web_scene(&source.to_string()).unwrap());
    let mut node = editor.document().node("example-cube").unwrap().clone();
    node.visible = !node.visible;
    editor.execute(SceneCommand::ReplaceNode(node.clone())).unwrap();
    assert_eq!(export_web(editor.document())["timeline"], source["timeline"]);
    node.transform.position[0] += node.transform.scale[0];
    editor.execute(SceneCommand::ReplaceNode(node)).unwrap();
    assert!(
      matches!(write_web_scene(editor.document()), Err(WebSceneError::WouldLoseData(issues))
      if issues.iter().any(|issue| issue.entry.contains("example-cube") && issue.reason.contains("keyframes")))
    );
  }

  #[test]
  fn clip_bound_root_requires_its_saved_name_and_pose() {
    let mut asset = cube(true);
    asset["media_file_token"] = "m_stage_fixture".into();
    asset["user_data"] = json!({"media_id": "m_stage_fixture"});
    let source = json!({
      "scene": [asset],
      "timeline": {
        "duration": 10,
        "fps": 30,
        "tracks": [],
        "clipLanes": [{"id": "lane", "objectUuid": "example-cube", "strip": {
          "id": "clip",
          "name": "Embedded motion",
          "sourceMediaId": "",
          "bakedClipIndex": 0,
          "startTime": 0,
          "duration": 2,
          "loop": false
        }}]
      }
    });
    let mut editor = SceneEditor::new(read_web_scene(&source.to_string()).unwrap());
    let mut node = editor.document().node("example-cube").unwrap().clone();
    node.visible = !node.visible;
    editor.execute(SceneCommand::ReplaceNode(node.clone())).unwrap();
    assert_eq!(export_web(editor.document())["timeline"], source["timeline"]);

    let mut renamed = node.clone();
    renamed.name.push_str(" (edited)");
    let mut moved = node;
    moved.transform.position[0] += moved.transform.scale[0];
    for edited in [renamed, moved] {
      editor.execute(SceneCommand::ReplaceNode(edited)).unwrap();
      assert!(
        matches!(write_web_scene(editor.document()), Err(WebSceneError::WouldLoseData(issues))
        if issues.iter().any(|issue| issue.entry.contains("example-cube") && issue.reason.contains("animation clip")))
      );
    }
  }

  #[test]
  fn precision_in_unmodeled_numbers_survives_native_reopen() {
    let digits = "123456789123456789123456789.0123456789";
    let source = format!(r#"{{"scene":[],"extension":{digits}}}"#);
    let native = read_web_scene(&source).unwrap().to_json().unwrap();
    let reloaded = StageDocument::from_json(&native).unwrap();
    let exported = write_web_scene(&reloaded).unwrap();
    assert!(exported.contains(digits));
  }

  #[test]
  fn rename_changes_the_outliner_field_without_removing_the_shape_key() {
    for has_shape_key in [true, false] {
      let mut source = json!({"scene": [cube(has_shape_key)]});
      let mut editor = SceneEditor::new(read_web_scene(&source.to_string()).unwrap());
      let mut node = editor.document().node("example-cube").unwrap().clone();
      node.name = "Placed block".into();
      editor.execute(SceneCommand::ReplaceNode(node)).unwrap();
      if has_shape_key {
        source["scene"][0]["object_name"] = "Placed block".into();
        assert_eq!(export_web(editor.document()), source);
      } else {
        assert!(
          matches!(write_web_scene(editor.document()), Err(WebSceneError::WouldLoseData(issues))
          if issues.iter().any(|issue| issue.entry.contains("example-cube")))
        );
      }
    }
  }

  fn cube(has_shape_key: bool) -> Value {
    let mut raw = json!({
      "object_uuid": "example-cube",
      "object_name": "Box",
      "object_user_data_name": "Fixture metadata",
      "media_file_token": "Parim",
      "position": {"x": 0, "y": 0, "z": 0},
      "rotation": {"x": 0, "y": 0, "z": 0},
      "scale": {"x": 1, "y": 1, "z": 1}
    });
    if has_shape_key {
      raw["user_data"] = json!({"shapeKey": "Box"});
    }
    raw
  }

  fn camera(id: &str, name: &str) -> Value {
    json!({
      "id": id,
      "label": name,
      "position": {"x": 1, "y": 2, "z": 3},
      "rotation": {"x": 0, "y": 0, "z": 0},
      "lookAt": {"x": 0, "y": 0, "z": 0},
      "focalLength": 35
    })
  }

  fn export_web(document: &StageDocument) -> Value {
    serde_json::from_str(&write_web_scene(document).unwrap()).unwrap()
  }
}
