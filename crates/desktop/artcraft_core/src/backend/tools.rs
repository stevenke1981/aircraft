//! Additional desktop tools, with their own events for compatibility with older UIs.

mod fal;

use std::path::PathBuf;

use artcraft_api_defs::generate::image::bg_removal::remove_image_background::RemoveImageBackgroundRequest;
use artcraft_api_defs::generate::video::edit::beeble_switchx_edit_video::BeebleSwitchXEditVideoRequest;
use artcraft_client::endpoints::generate::image::bg_removal::remove_image_background::remove_image_background;
use artcraft_client::endpoints::generate::video::edit::beeble_switchx_edit_video::beeble_switchx_edit_video;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use tokens::tokens::media_files::MediaFileToken;

use super::wire::MediaFile;
use super::{Backend, api_message, api_status, basic_json_post_request, job_tokens};

#[derive(Clone, Debug, PartialEq)]
pub enum ToolRequest {
  RemoveBackground { image: String, maybe_fal_url: Option<String> },
  BackgroundChange { video: String, image: String, prompt: String },
  Angles { image: String, model: String, yaw: i16, pitch: i16, zoom: u8 },
  Asset { kind: AssetKind, model: String, images: Vec<String>, prompt: String },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum AssetKind {
  Mesh,
  Splat,
}

#[derive(Clone, Debug, Deserialize)]
pub struct AssetModel {
  pub model: String,
  pub full_name: Option<String>,
  pub is_disabled: Option<bool>,
  pub image_input_supported: Option<bool>,
  pub image_references_supported: Option<bool>,
  pub image_references_max: Option<u16>,
  pub text_prompt_supported: Option<bool>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct ToolAsset {
  #[serde(flatten)]
  pub file: MediaFile,
  #[serde(default)]
  cover_image: Cover,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct Cover {
  maybe_links: Option<CoverLinks>,
}

#[derive(Clone, Debug, Deserialize)]
struct CoverLinks {
  cdn_url: String,
  #[serde(default)]
  thumbnail_template: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToolSubmission {
  Session(Vec<String>),
  Fal(String),
}

pub enum ToolEvent {
  Submitted { id: u64, result: Result<ToolSubmission, String> },
  Cost { id: u64, result: Result<Option<u64>, String> },
  Models(AssetKind, Result<Vec<AssetModel>, String>),
  Asset { id: u64, result: Result<Box<ToolAsset>, String> },
  Failed { request: FailedRequest, message: String },
}

pub enum FailedRequest {
  Poll,
  Batch(String),
  Prompt(String),
  Delete(String),
  Download(PathBuf),
}

#[derive(Deserialize)]
struct ModelList {
  models: Vec<AssetModel>,
}

impl Backend {
  /// Opts in to correlated failures for the existing desktop calls.
  pub fn enable_tool_failures(&mut self) {
    self.report_tool_failures = true;
  }

  pub fn drain_tool_events(&self) -> Vec<ToolEvent> {
    self.tools_rx.try_iter().collect()
  }

  pub fn load_asset_models(&self, kind: AssetKind) {
    let api = self.api();
    let tools = self.tools_tx.clone();
    self.spawn(move |_| async move {
      let path = format!("/v1/omni_gen/models/{}?provider=artcraft", kind.path());
      let result = api
        .get_json::<ModelList>(&path)
        .await
        .map(|list| list.models.into_iter().filter(|model| model.supports_images(kind)).collect());
      let _ = tools.send(ToolEvent::Models(kind, result));
    });
  }

  pub fn estimate_tool(&self, id: u64, request: ToolRequest) {
    let api = self.api();
    let tools = self.tools_tx.clone();
    self.spawn(move |_| async move {
      let result = match request.omni_fields(true) {
        Some((kind, fields)) => {
          let path = format!("/v1/omni_gen/cost/{kind}");
          basic_json_post_request::<_, Value>(&api.host, &path, api.creds.as_ref(), fields)
            .await
            .map(|value| value.get("cost_in_credits").and_then(Value::as_u64))
            .map_err(|error| api_message(&error))
        },
        None => Ok(None),
      };
      let _ = tools.send(ToolEvent::Cost { id, result });
    });
  }

  pub fn submit_tool(&self, id: u64, request: ToolRequest) {
    let api = self.api();
    let accounts = self.accounts.clone();
    let jobs = self.jobs.clone();
    let ctx = self.ctx.clone();
    let tools = self.tools_tx.clone();
    self.spawn(move |tx| async move {
      let mut provider_job = None;
      let result = if api.creds.is_none() {
        Err("Sign in to ArtCraft before submitting this tool.".into())
      } else if let ToolRequest::RemoveBackground { maybe_fal_url: Some(url), .. } = &request {
        fal::submit_background(&accounts, url).await.map(|job| {
          let submission = ToolSubmission::Fal(job.id.clone());
          provider_job = Some(job);
          submission
        })
      } else {
        request.submit_artcraft(&api).await.map(ToolSubmission::Session)
      };
      let refresh_credits = matches!(&result, Ok(ToolSubmission::Session(_)));
      let _ = tools.send(ToolEvent::Submitted { id, result });
      if let Some(job) = provider_job {
        jobs.put(job);
      }
      ctx.request_repaint();
      if refresh_credits {
        api.send_credits(&tx).await;
      }
    });
  }

  pub fn load_tool_asset(&self, id: u64, token: String) {
    let api = self.api();
    let tools = self.tools_tx.clone();
    self.spawn(move |_| async move {
      #[derive(Deserialize)]
      struct Reply {
        media_file: ToolAsset,
      }
      let result =
        if token.is_empty() || !token.bytes().all(|ch| ch.is_ascii_alphanumeric() || ch == b'_' || ch == b'-') {
          Err("ArtCraft returned an invalid media token.".to_owned())
        } else {
          api
            .get_json::<Reply>(&format!("/v1/media_files/file/{token}"))
            .await
            .map(|response| Box::new(response.media_file))
        };
      let _ = tools.send(ToolEvent::Asset { id, result });
    });
  }
}

impl ToolRequest {
  pub fn has_estimate(&self) -> bool {
    matches!(self, Self::Angles { .. } | Self::Asset { .. })
  }

  async fn submit_artcraft(self, api: &super::Api) -> Result<Vec<String>, String> {
    let idempotency = uuid::Uuid::new_v4().to_string();
    let creds = api.creds.as_ref();
    match self {
      Self::RemoveBackground { image, .. } => {
        let response = remove_image_background(
          &api.host,
          creds,
          RemoveImageBackgroundRequest {
            uuid_idempotency_token: idempotency,
            media_file_token: Some(MediaFileToken::new(image)),
          },
        )
        .await
        .map_err(|error| api_message(&error))?;
        accepted([response.inference_job_token.to_string()])
          .filter(|_| response.success)
          .ok_or_else(rejected)
      },
      Self::BackgroundChange { video, image, prompt } => {
        let response = beeble_switchx_edit_video(
          &api.host,
          creds,
          BeebleSwitchXEditVideoRequest {
            uuid_idempotency_token: idempotency,
            source_video_media_token: Some(MediaFileToken::new(video)),
            reference_image_media_token: Some(MediaFileToken::new(image)),
            prompt: optional_text(&prompt),
          },
        )
        .await
        .map_err(|error| match api_status(&error) {
          Some(404 | 501) => "Background Change is unavailable on this ArtCraft server.".to_owned(),
          _ => api_message(&error),
        })?;
        accepted([response.inference_job_token.to_string()])
          .filter(|_| response.success)
          .ok_or_else(rejected)
      },
      _ => {
        let (kind, mut fields) = self.omni_fields(false).ok_or_else(rejected)?;
        fields.insert("idempotency_token".into(), json!(idempotency));
        let path = format!("/v1/omni_gen/generate/{kind}");
        let response = basic_json_post_request::<_, Value>(&api.host, &path, creds, fields)
          .await
          .map_err(|error| api_message(&error))?;
        accepted(job_tokens(&response))
          .filter(|_| response.get("success").and_then(Value::as_bool) != Some(false))
          .ok_or_else(rejected)
      },
    }
  }

  fn omni_fields(&self, estimate: bool) -> Option<(&'static str, Map<String, Value>)> {
    let (kind, mut fields) = match self {
      Self::Angles { image, model, yaw, pitch, zoom } => {
        let fields = Map::from_iter([
          ("model".into(), json!(model)),
          ("image_media_tokens".into(), json!([image])),
          ("adjust_horizontal_angle".into(), json!(yaw)),
          ("adjust_vertical_angle".into(), json!(pitch)),
          ("adjust_zoom".into(), json!(zoom)),
        ]);
        ("image", fields)
      },
      Self::Asset { kind, model, images, prompt } => {
        let mut fields =
          Map::from_iter([("model".into(), json!(model)), ("reference_image_media_tokens".into(), json!(images))]);
        if let Some(prompt) = optional_text(prompt).filter(|_| !estimate) {
          fields.insert("prompt".into(), json!(prompt));
        }
        (kind.path(), fields)
      },
      _ => return None,
    };
    if kind == "image" {
      if estimate {
        fields.insert("image_batch_count".into(), json!(1));
      } else {
        fields.insert("prompt".into(), json!(""));
      }
    }
    Some((kind, fields))
  }
}

impl AssetKind {
  fn path(self) -> &'static str {
    match self {
      Self::Mesh => "mesh",
      Self::Splat => "splat",
    }
  }
}

impl AssetModel {
  fn supports_images(&self, kind: AssetKind) -> bool {
    self.is_disabled != Some(true)
      && !self.model.is_empty()
      && match kind {
        AssetKind::Mesh => self.image_input_supported == Some(true),
        AssetKind::Splat => self.image_references_supported == Some(true),
      }
  }
}

impl ToolAsset {
  /// Use a 3D file's cover image, never its GLB/SPZ data as an image.
  pub fn thumbnail(&self) -> Option<String> {
    if matches!(self.file.media_class.as_deref(), Some("mesh" | "splat" | "dimensional")) {
      let links = self.cover_image.maybe_links.as_ref()?;
      if !links.thumbnail_template.is_empty() {
        Some(links.thumbnail_template.replace("{WIDTH}", "512"))
      } else {
        (!links.cdn_url.is_empty()).then(|| links.cdn_url.clone())
      }
    } else {
      self.file.thumbnail(512)
    }
  }
}

fn optional_text(text: &str) -> Option<String> {
  let value = text.trim();
  (!value.is_empty()).then(|| value.to_owned())
}

fn accepted(tokens: impl IntoIterator<Item = String>) -> Option<Vec<String>> {
  let tokens = tokens.into_iter().filter(|token| !token.trim().is_empty()).collect::<Vec<_>>();
  (!tokens.is_empty()).then_some(tokens)
}

fn rejected() -> String {
  "ArtCraft did not confirm a generation job.".to_owned()
}

#[cfg(test)]
mod tests;
