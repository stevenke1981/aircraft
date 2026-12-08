//! Edit and exchange ArtCraft 3D Stage documents from a UI or automation host.
#![forbid(unsafe_code)]

pub mod asset;
mod document;
mod editor;
pub mod project;
pub mod viewport;
pub mod web;

pub use document::{
  AssetReference, CameraOutput, MaterialColor, NodeKind, PrimitiveKind, STAGE_VERSION, StageCamera, StageDocument, StageError,
  StageMaterial, StageNode, StagePlaceholder, Transform,
};
pub use editor::{DragPreview, SceneCommand, SceneEditor, StageSession, StageTool, ViewportCamera};
