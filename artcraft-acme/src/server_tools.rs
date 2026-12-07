//! The server-backed tools use the same uploads, polling and library as creation.

pub(crate) mod view;

use std::array;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use artcraft_core::backend::UploadedMedia;
use artcraft_core::backend::canvas::CanvasRequest;
use artcraft_core::backend::providers::jobs::ProviderJob;
use artcraft_core::backend::tools::{AssetKind, AssetModel, ToolEvent, ToolRequest, ToolSubmission};
use artcraft_core::backend::wire::{Job, JobPhase, MediaFile};
use artcraft_core::refs::RefKind;

use crate::workspace::is_http_url;

#[cfg(test)]
mod tests;

const CALL_WAIT: Duration = Duration::from_secs(90);
const JOB_WAIT: Duration = Duration::from_secs(30 * 60);
const MAX_HISTORY: usize = 80;
const ANGLE_MODELS: [&str; 2] = ["flux_2_lora_angles", "qwen_edit_2511_angles"];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Tool {
  BackgroundRemoval,
  BackgroundChange,
  Angles,
  Object,
  World,
  ImageWatermark,
  VideoWatermark,
  Canvas,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum Setting {
  Fal(bool),
  AngleModel(usize),
  Yaw(i16),
  Pitch(i16),
  Zoom(u8),
  AssetModel(usize),
  RetryModels,
  RetryPrice,
}

pub(crate) struct ServerTools {
  drafts: [Draft; Tool::ALL.len()],
  catalogs: [Catalog; 2],
  jobs: Vec<Record>,
  last_jobs: Vec<Job>,
  pub fal_connected: bool,
}

#[derive(Default)]
struct Draft {
  sources: Vec<Input>,
  reference: Vec<Input>,
  prompt: String,
  fal: bool,
  model: usize,
  yaw: i16,
  pitch: i16,
  zoom: u8,
  maybe_quote: Option<Quote>,
}

#[derive(Default)]
enum Catalog {
  #[default]
  Idle,
  Loading,
  Ready(Vec<AssetModel>),
  Error(String),
}

struct Input {
  name: String,
  id: u64,
  state: InputState,
}

enum InputState {
  Uploading,
  Ready(UploadedMedia),
  Failed(String),
}

struct Quote {
  request: ToolRequest,
  id: u64,
  state: QuoteState,
}

enum QuoteState {
  Pending,
  Price(Option<u64>),
  Failed,
}

pub(crate) enum Request {
  Upload(u64, RefKind, PathBuf),
  Models(AssetKind),
  Estimate(u64, ToolRequest),
  Submit(u64, ToolRequest),
  Canvas(u64, CanvasRequest),
  Asset(u64, String),
  Batch(String, String),
}

struct Record {
  id: u64,
  tool: Tool,
  expires: Instant,
  state: JobState,
}

enum JobState {
  Submitting,
  Session { token: String, progress: u8 },
  Fal(String),
  Batch(String),
  Asset(Box<MediaFile>),
  Done { file: Box<MediaFile>, cover: Option<String> },
  Failed(String),
}

pub(crate) struct Completed {
  pub tool: Tool,
  pub file: MediaFile,
  pub cover: Option<String>,
}

impl ServerTools {
  pub fn new() -> Self {
    Self {
      drafts: array::from_fn(|_| Draft::default()),
      catalogs: array::from_fn(|_| Catalog::Idle),
      jobs: Vec::new(),
      last_jobs: Vec::new(),
      fal_connected: false,
    }
  }

  pub fn mock(&mut self, now: Instant, next: &mut u64) {
    let tool = Tool::Angles;
    let mut add = |state| self.jobs.push(Record { id: next_id(next), tool, expires: now + JOB_WAIT, state });
    add(JobState::Session { token: "sample-angle".into(), progress: 48 });
    add(JobState::Failed("Sample job failed to render.".into()));
    let file = MediaFile {
      token: "evening-ridge".into(),
      maybe_title: Some("Evening Ridge".into()),
      media_type: "png".into(),
      media_class: Some("image".into()),
      ..MediaFile::default()
    };
    add(JobState::Done { file: Box::new(file), cover: None });
  }

  pub fn reset_session(&mut self) {
    for draft in &mut self.drafts {
      draft.sources.clear();
      draft.reference.clear();
      draft.maybe_quote = None;
    }
    self.jobs.clear();
    self.last_jobs.clear();
  }

  pub fn restore_fal(&mut self, jobs: Vec<ProviderJob>, now: Instant, next: &mut u64) {
    for job in jobs.into_iter().filter(|job| job.model_id == "rembg") {
      self.jobs.push(Record {
        id: next_id(next),
        tool: Tool::BackgroundRemoval,
        expires: now + JOB_WAIT,
        state: JobState::Fal(job.id),
      });
    }
  }

  pub fn prompt(&self, tool: Tool) -> &str {
    &self.drafts[tool.index()].prompt
  }

  pub fn set_prompt(&mut self, tool: Tool, prompt: String) {
    self.drafts[tool.index()].prompt = prompt;
  }

  pub fn prompt_supported(&self, tool: Tool) -> bool {
    tool.with_prompt() && self.asset_model(tool).is_none_or(|model| model.text_prompt_supported != Some(false))
  }

  pub fn max_inputs(&self, tool: Tool) -> usize {
    if tool == Tool::World {
      self
        .asset_model(tool)
        .and_then(|model| model.image_references_max)
        .map_or(1, |value| usize::from(value.clamp(1, 10)))
    } else {
      1
    }
  }

  pub fn choose_files(
    &mut self,
    tool: Tool,
    second: bool,
    paths: Vec<PathBuf>,
    mocking: bool,
    next: &mut u64,
  ) -> Vec<Request> {
    if paths.is_empty() || !tool.available() || (second && tool != Tool::BackgroundChange) {
      return Vec::new();
    }
    let limit = if second { 1 } else { self.max_inputs(tool) };
    let draft = &mut self.drafts[tool.index()];
    let inputs = if second { &mut draft.reference } else { &mut draft.sources };
    inputs.clear();
    let kind = if tool == Tool::BackgroundChange && !second {
      RefKind::Video
    } else {
      RefKind::Image
    };
    let mut requests = Vec::new();
    for path in paths.into_iter().take(limit) {
      let Some(name) = path.file_name().map(|name| name.to_string_lossy().into_owned()) else {
        continue;
      };
      let id = next_id(next);
      inputs.push(Input {
        name,
        id,
        state: if mocking {
          InputState::Failed("Uploads require live mode.".into())
        } else {
          InputState::Uploading
        },
      });
      if !mocking {
        requests.push(Request::Upload(id, kind, path));
      }
    }
    draft.maybe_quote = None;
    requests
  }

  pub fn uploaded(&mut self, id: u64, result: Result<UploadedMedia, String>) -> bool {
    if let Some(input) = self
      .drafts
      .iter_mut()
      .flat_map(|draft| draft.sources.iter_mut().chain(&mut draft.reference))
      .find(|input| input.id == id && matches!(input.state, InputState::Uploading))
    {
      input.state = match result {
        Ok(media) if !media.token.is_empty() => InputState::Ready(media),
        Ok(_) => InputState::Failed("ArtCraft returned an empty upload token.".into()),
        Err(message) => InputState::Failed(message),
      };
      true
    } else {
      false
    }
  }

  pub fn settings(&mut self, tool: Tool, setting: Setting) {
    let draft = &mut self.drafts[tool.index()];
    match setting {
      Setting::Fal(value) => draft.fal = value,
      Setting::AngleModel(model) | Setting::AssetModel(model) => draft.model = model,
      Setting::Yaw(value) => draft.yaw = value,
      Setting::Pitch(value) => draft.pitch = value,
      Setting::Zoom(value) => draft.zoom = value,
      Setting::RetryModels => {
        if let Some(kind) = tool.asset_kind() {
          self.catalogs[asset_index(kind)] = Catalog::Idle;
        }
      },
      Setting::RetryPrice => draft.maybe_quote = None,
    }
  }

  pub fn frame(&mut self, tool: Option<Tool>, can_quote: bool, now: Instant, next: &mut u64) -> Vec<Request> {
    for record in &mut self.jobs {
      if record.expires <= now && record.state.active() {
        let state = std::mem::replace(
          &mut record.state,
          JobState::Failed("ArtCraft did not confirm the result. Check Library for updates.".into()),
        );
        if let JobState::Asset(file) = state
          && is_http_url(&file.media_links.cdn_url)
        {
          record.state = JobState::Done { file, cover: None };
        }
      }
    }
    let Some(tool) = tool else {
      return Vec::new();
    };
    if let Some(kind) = tool.asset_kind() {
      let catalog = &mut self.catalogs[asset_index(kind)];
      if matches!(catalog, Catalog::Idle) {
        *catalog = Catalog::Loading;
        return vec![Request::Models(kind)];
      }
    }
    let Some(estimate) = self.estimate_request(tool).filter(|_| can_quote) else {
      return Vec::new();
    };
    let draft = &mut self.drafts[tool.index()];
    if draft.maybe_quote.as_ref().is_some_and(|quote| quote.request == estimate) {
      return Vec::new();
    }
    let id = next_id(next);
    draft.maybe_quote = Some(Quote { request: estimate.clone(), id, state: QuoteState::Pending });
    vec![Request::Estimate(id, estimate)]
  }

  pub fn submit(&mut self, tool: Tool, now: Instant, next: &mut u64) -> Option<Request> {
    let request = self.tool_request(tool)?;
    let id = self.register_job(tool, now, next)?;
    Some(Request::Submit(id, request))
  }

  pub fn submit_canvas(&mut self, request: CanvasRequest, now: Instant, next: &mut u64) -> Option<Request> {
    let id = self.register_job(Tool::Canvas, now, next)?;
    Some(Request::Canvas(id, request))
  }

  fn register_job(&mut self, tool: Tool, now: Instant, next: &mut u64) -> Option<u64> {
    if self.busy(tool) {
      return None;
    }
    let id = next_id(next);
    if self.jobs.len() >= MAX_HISTORY {
      let older = self.jobs.iter().rposition(|record| !record.state.active())?;
      self.jobs.remove(older);
    }
    self.jobs.insert(0, Record { tool, id, expires: now + CALL_WAIT, state: JobState::Submitting });
    Some(id)
  }

  pub fn tool_event(&mut self, event: ToolEvent, now: Instant, next: &mut u64) -> (Vec<Request>, Option<Completed>) {
    match event {
      ToolEvent::Models(kind, result) => {
        let tool = if kind == AssetKind::Mesh { Tool::Object } else { Tool::World };
        self.catalogs[asset_index(kind)] = match result {
          Ok(models) => {
            let preference: &[&str] = if kind == AssetKind::Mesh {
              &["hunyuan_3d_3"]
            } else {
              &["marble_1p1", "marble_1p0"]
            };
            self.drafts[tool.index()].model = preference
              .iter()
              .find_map(|preferred| models.iter().position(|model| model.model == *preferred))
              .unwrap_or(0);
            Catalog::Ready(models)
          },
          Err(error) => Catalog::Error(error),
        };
      },
      ToolEvent::Cost { id, result } => {
        if let Some(quote) =
          self.drafts.iter_mut().filter_map(|draft| draft.maybe_quote.as_mut()).find(|quote| quote.id == id)
        {
          quote.state = result.map_or(QuoteState::Failed, QuoteState::Price);
        }
      },
      ToolEvent::Submitted { id, result } => {
        let Some(index) =
          self.jobs.iter().position(|record| record.id == id && matches!(record.state, JobState::Submitting))
        else {
          return (Vec::new(), None);
        };
        let record = &mut self.jobs[index];
        record.expires = now + JOB_WAIT;
        match result {
          Ok(ToolSubmission::Fal(token)) => record.state = JobState::Fal(token),
          Ok(ToolSubmission::Session(tokens)) => {
            let tool = record.tool;
            let mut tokens = tokens.into_iter();
            let Some(token) = tokens.next() else {
              record.state = JobState::Failed("ArtCraft returned no job token.".into());
              return (Vec::new(), None);
            };
            record.state = JobState::Session { token, progress: 0 };
            for token in tokens {
              self.jobs.insert(
                index + 1,
                Record {
                  id: next_id(next),
                  tool,
                  expires: now + JOB_WAIT,
                  state: JobState::Session { token, progress: 0 },
                },
              );
            }
            return (self.project_jobs(now), None);
          },
          Err(message) => record.state = JobState::Failed(message),
        }
      },
      ToolEvent::Asset { id, result } => {
        if let Some(record) =
          self.jobs.iter_mut().find(|record| record.id == id && matches!(record.state, JobState::Asset(_)))
        {
          let JobState::Asset(fallback) =
            std::mem::replace(&mut record.state, JobState::Failed("Result unavailable.".into()))
          else {
            return (Vec::new(), None);
          };
          let (file, cover) = match result {
            Ok(asset) if asset.file.token == fallback.token && !asset.file.media_links.cdn_url.is_empty() => {
              let cover = asset.thumbnail();
              (asset.file, cover)
            },
            _ => (*fallback, None),
          };
          if file.media_links.cdn_url.is_empty() {
            record.state = JobState::Failed("The job finished, but ArtCraft did not return the file.".into());
          } else {
            record.state = JobState::Done { file: Box::new(file.clone()), cover: cover.clone() };
            return (Vec::new(), Some(Completed { tool: record.tool, file, cover }));
          }
        }
      },
      ToolEvent::Failed { .. } => {},
    }
    (Vec::new(), None)
  }

  pub fn poll_jobs(&mut self, jobs: &[Job], now: Instant) -> Vec<Request> {
    self.last_jobs = jobs.to_vec();
    self.project_jobs(now)
  }

  pub fn fal_finished(&mut self, token: String, batch: String, now: Instant) -> Option<Request> {
    let record = self.jobs.iter_mut().find(|record| matches!(&record.state, JobState::Fal(id) if *id == token))?;
    record.expires = now + CALL_WAIT;
    record.state = JobState::Batch(token.clone());
    Some(Request::Batch(token, batch))
  }

  pub fn fal_failed(&mut self, token: &str, message: String) -> bool {
    if let Some(record) = self
      .jobs
      .iter_mut()
      .find(|record| matches!(&record.state, JobState::Fal(id) | JobState::Batch(id) if id == token))
    {
      record.state = JobState::Failed(message);
      true
    } else {
      false
    }
  }

  pub fn batch(&mut self, token: &str, items: &[MediaFile]) -> Option<Completed> {
    let record = self.jobs.iter_mut().find(|record| matches!(&record.state, JobState::Batch(id) if id == token))?;
    let Some(file) =
      items.iter().find(|file| !file.token.is_empty() && !file.media_links.cdn_url.is_empty()).cloned()
    else {
      record.state = JobState::Failed("fal finished, but the Library batch contained no image.".into());
      return None;
    };
    record.state = JobState::Done { cover: file.thumbnail(512), file: Box::new(file.clone()) };
    Some(Completed { tool: record.tool, file, cover: None })
  }

  pub fn output(&self, tool: Tool, key: &str) -> Option<&MediaFile> {
    let id = key.parse::<u64>().ok()?;
    let record = self.jobs.iter().find(|record| record.id == id && record.tool == tool)?;
    if let JobState::Done { file, .. } = &record.state { Some(file) } else { None }
  }

  pub fn delete(&mut self, token: &str) {
    self
      .jobs
      .retain(|record| !matches!(&record.state, JobState::Done { file, .. } if file.token == token));
  }

  pub fn panel(&self, tool: Tool, signed_in: bool, mocking: bool) -> PanelData {
    let draft = &self.drafts[tool.index()];
    let can_upload = tool.available() && (signed_in || mocking);
    let busy = self.busy(tool);
    let request = self.tool_request(tool);
    let mut notice = if !tool.available() {
      Some("This tool has no ArtCraft processing endpoint yet.".to_owned())
    } else if mocking {
      Some("Start in live mode to submit jobs.".to_owned())
    } else if !signed_in {
      Some("Sign in to upload files and generate.".to_owned())
    } else if tool == Tool::BackgroundRemoval && draft.fal && !self.fal_connected {
      Some("Connect fal in ArtCraft Settings.".to_owned())
    } else if tool == Tool::BackgroundRemoval
      && draft.fal
      && draft
        .sources
        .first()
        .and_then(Input::media)
        .is_some_and(|file| !file.full_url.as_deref().is_some_and(is_http_url))
    {
      Some("fal needs a source link. Choose the file again.".to_owned())
    } else if tool == Tool::BackgroundRemoval && draft.fal {
      Some("fal bills your connected account.".to_owned())
    } else if draft.sources.len() > self.max_inputs(tool) {
      Some(format!("This model accepts up to {} images. Choose references again.", self.max_inputs(tool)))
    } else {
      None
    };
    let mut settings = self.controls(tool);
    let verb = tool.verb();
    let mut submit = verb.to_owned();
    if busy {
      submit = "Submitting…".into();
    } else if let Some(quote) = &draft.maybe_quote
      && self.estimate_request(tool).as_ref() == Some(&quote.request)
    {
      match quote.state {
        QuoteState::Pending => submit = format!("{verb} · estimating…"),
        QuoteState::Price(Some(cost)) => submit = format!("{verb} · {cost} credits"),
        QuoteState::Price(None) | QuoteState::Failed => {
          notice.get_or_insert_with(|| "Credit estimate unavailable.".to_owned());
          settings.push(view::SettingControl { label: "Retry price".into(), action: Setting::RetryPrice });
        },
      }
    }
    if let Some(kind) = tool.asset_kind() {
      match &self.catalogs[asset_index(kind)] {
        Catalog::Loading | Catalog::Idle if signed_in => {
          notice.get_or_insert_with(|| "Loading models…".into());
        },
        Catalog::Ready(models) if models.is_empty() => {
          notice.get_or_insert_with(|| "No model accepts image inputs.".into());
        },
        Catalog::Error(message) => {
          notice.get_or_insert_with(|| format!("Could not load models. {message}"));
          settings.push(view::SettingControl { label: "Retry models".into(), action: Setting::RetryModels });
        },
        _ => {},
      }
    }
    for item in draft.sources.iter().chain(&draft.reference) {
      if let InputState::Failed(message) = &item.state {
        notice = Some(message.clone());
      }
    }
    PanelData {
      primary: input_label(&draft.sources),
      reference: input_label(&draft.reference),
      submit,
      can_upload,
      can_submit: signed_in && !busy && request.is_some(),
      notice,
      settings,
    }
  }

  pub fn cards(&self, tool: Tool) -> Vec<CardData> {
    self
      .jobs
      .iter()
      .filter(|record| record.tool == tool)
      .take(12)
      .map(|record| {
        let mut card = CardData {
          key: record.id.to_string(),
          title: tool.label().to_owned(),
          status: String::new(),
          image: None,
          available: false,
        };
        match &record.state {
          JobState::Submitting => card.status = "Submitting…".into(),
          JobState::Session { progress, .. } => {
            card.status = if *progress > 0 { format!("Generating · {progress}%") } else { "Queued".into() }
          },
          JobState::Fal(_) => card.status = "Generating on fal…".into(),
          JobState::Batch(_) | JobState::Asset(_) => card.status = "Loading result…".into(),
          JobState::Failed(message) => card.status = format!("Failed · {message}"),
          JobState::Done { file, cover } => {
            if let Some(title) = &file.maybe_title {
              card.title = title.clone();
            }
            card.status = if file.media_type.is_empty() {
              "Ready".into()
            } else {
              format!("Ready · {}", file.media_type.to_uppercase())
            };
            card.available = is_http_url(&file.media_links.cdn_url);
            card.image = cover.clone().or_else(|| tool.asset_kind().is_none().then(|| file.thumbnail(512)).flatten());
          },
        }
        card
      })
      .collect()
  }

  fn controls(&self, tool: Tool) -> Vec<view::SettingControl> {
    let draft = &self.drafts[tool.index()];
    let step = |label, action| view::SettingControl { label, action };
    match tool {
      Tool::BackgroundRemoval => {
        vec![step(format!("Provider · {}", if draft.fal { "fal BYO" } else { "ArtCraft" }), Setting::Fal(!draft.fal))]
      },
      Tool::Angles => vec![
        step(
          if draft.model == 0 { "Model · FLUX.2" } else { "Model · Qwen" }.into(),
          Setting::AngleModel((draft.model + 1) % ANGLE_MODELS.len()),
        ),
        step(format!("Rotate · {}°", draft.yaw), Setting::Yaw((draft.yaw + 45).rem_euclid(360))),
        step(
          format!("Tilt · {}°", draft.pitch),
          Setting::Pitch(if draft.pitch >= 60 { -30 } else { draft.pitch + 30 }),
        ),
        step(format!("Zoom · {}", draft.zoom), Setting::Zoom((draft.zoom + 5) % 15)),
      ],
      Tool::Object | Tool::World => {
        let Some(kind) = tool.asset_kind() else {
          return Vec::new();
        };
        let Catalog::Ready(models) = &self.catalogs[asset_index(kind)] else {
          return Vec::new();
        };
        let Some(model) = models.get(draft.model) else {
          return Vec::new();
        };
        let name = model.full_name.as_deref().unwrap_or(&model.model);
        vec![step(format!("Model · {name}"), Setting::AssetModel((draft.model + 1) % models.len()))]
      },
      _ => Vec::new(),
    }
  }

  pub fn busy(&self, tool: Tool) -> bool {
    self.jobs.iter().any(|record| record.tool == tool && matches!(record.state, JobState::Submitting))
  }

  fn asset_model(&self, tool: Tool) -> Option<&AssetModel> {
    let Catalog::Ready(models) = &self.catalogs[asset_index(tool.asset_kind()?)] else {
      return None;
    };
    models.get(self.drafts[tool.index()].model)
  }

  fn tool_request(&self, tool: Tool) -> Option<ToolRequest> {
    let draft = &self.drafts[tool.index()];
    let media = draft.sources.iter().map(Input::media).collect::<Option<Vec<_>>>()?;
    let source = media.first()?;
    let image = || source.token.clone();
    Some(match tool {
      Tool::BackgroundRemoval if draft.fal && !self.fal_connected => return None,
      Tool::BackgroundRemoval => ToolRequest::RemoveBackground {
        image: image(),
        maybe_fal_url: if draft.fal {
          Some(source.full_url.clone().filter(|link| is_http_url(link))?)
        } else {
          None
        },
      },
      Tool::BackgroundChange => ToolRequest::BackgroundChange {
        video: image(),
        image: draft.reference.first()?.media()?.token.clone(),
        prompt: draft.prompt.clone(),
      },
      Tool::Angles => ToolRequest::Angles {
        image: image(),
        model: ANGLE_MODELS.get(draft.model)?.to_string(),
        yaw: draft.yaw,
        pitch: draft.pitch,
        zoom: draft.zoom,
      },
      Tool::Object | Tool::World => {
        let model = self.asset_model(tool)?;
        if media.len() > self.max_inputs(tool) {
          return None;
        }
        ToolRequest::Asset {
          kind: tool.asset_kind()?,
          model: model.model.clone(),
          images: media.into_iter().map(|file| file.token.clone()).collect(),
          prompt: if model.text_prompt_supported == Some(false) {
            String::new()
          } else {
            draft.prompt.clone()
          },
        }
      },
      _ => return None,
    })
  }

  fn estimate_request(&self, tool: Tool) -> Option<ToolRequest> {
    if let Some(mut request) = self.tool_request(tool).filter(ToolRequest::has_estimate) {
      if let ToolRequest::Asset { prompt, .. } = &mut request {
        prompt.clear();
      }
      return Some(request);
    }
    let draft = &self.drafts[tool.index()];
    if tool == Tool::Angles {
      return Some(ToolRequest::Angles {
        image: "mf_estimate_0".into(),
        model: ANGLE_MODELS.get(draft.model)?.to_string(),
        yaw: draft.yaw,
        pitch: draft.pitch,
        zoom: draft.zoom,
      });
    }
    let kind = tool.asset_kind()?;
    let model = self.asset_model(tool)?;
    let count = draft.sources.len().max(1).min(self.max_inputs(tool));
    Some(ToolRequest::Asset {
      kind,
      model: model.model.clone(),
      images: (0..count).map(|i| format!("mf_estimate_{i}")).collect(),
      prompt: String::new(),
    })
  }

  fn project_jobs(&mut self, now: Instant) -> Vec<Request> {
    let mut requests = Vec::new();
    for record in &mut self.jobs {
      let JobState::Session { token, progress } = &mut record.state else {
        continue;
      };
      let Some(job) = self.last_jobs.iter().find(|job| job.job_token == *token) else {
        continue;
      };
      match job.status.phase() {
        JobPhase::Running => *progress = job.status.progress_percentage,
        JobPhase::Failed => {
          record.state =
            JobState::Failed(job.status.maybe_failure_message.clone().unwrap_or_else(|| job.status.failure_reason()))
        },
        JobPhase::Succeeded => {
          let Some(result) = job.maybe_result.as_ref().filter(|result| !result.entity_token.is_empty()) else {
            continue;
          };
          let mut file = MediaFile {
            token: result.entity_token.clone(),
            media_class: Some(record.tool.media_class().into()),
            media_links: result.media_links.clone(),
            maybe_batch_token: result.maybe_batch_token.clone(),
            maybe_prompt_token: job.request.maybe_prompt_token.clone(),
            maybe_model_type: job.request.maybe_model_type.clone(),
            created_at: job.created_at.clone(),
            ..MediaFile::default()
          };
          file.media_type = extension(&file.media_links.cdn_url).unwrap_or_default();
          record.expires = now + CALL_WAIT;
          requests.push(Request::Asset(record.id, file.token.clone()));
          record.state = JobState::Asset(Box::new(file));
        },
      }
    }
    requests
  }
}

impl Tool {
  pub const ALL: [Self; 8] = [
    Self::BackgroundRemoval,
    Self::BackgroundChange,
    Self::Angles,
    Self::Object,
    Self::World,
    Self::ImageWatermark,
    Self::VideoWatermark,
    Self::Canvas,
  ];

  pub fn label(self) -> &'static str {
    match self {
      Self::BackgroundRemoval => "Remove Background",
      Self::BackgroundChange => "Background Change",
      Self::Angles => "Image Angles",
      Self::Object => "Image to 3D Object",
      Self::World => "Image to 3D World",
      Self::ImageWatermark => "Image Watermark Remover",
      Self::VideoWatermark => "Video Watermark Remover",
      Self::Canvas => "Draw",
    }
  }

  pub fn detail(self) -> &'static str {
    match self {
      Self::BackgroundRemoval => "Isolate the subject of an image.",
      Self::BackgroundChange => "Use an image to replace a video's background.",
      Self::Angles => "Change the camera angle and zoom of an image.",
      Self::Object => "Build a 3D object from one reference image.",
      Self::World => "Build a World Labs scene from reference images.",
      Self::ImageWatermark | Self::VideoWatermark => "Processing is unavailable.",
      Self::Canvas => "Draw in layers and paint a mask for inpainting.",
    }
  }

  pub fn slug(self) -> &'static str {
    match self {
      Self::BackgroundRemoval => "remove-background",
      Self::BackgroundChange => "background-change",
      Self::Angles => "image-angles",
      Self::Object => "create-object",
      Self::World => "create-world",
      Self::ImageWatermark => "image-watermark-remover",
      Self::VideoWatermark => "video-watermark-remover",
      Self::Canvas => "draw",
    }
  }

  pub fn available(self) -> bool {
    !matches!(self, Self::ImageWatermark | Self::VideoWatermark)
  }

  pub fn with_prompt(self) -> bool {
    matches!(self, Self::BackgroundChange | Self::Object | Self::World)
  }

  fn index(self) -> usize {
    self as usize
  }

  fn asset_kind(self) -> Option<AssetKind> {
    match self {
      Self::Object => Some(AssetKind::Mesh),
      Self::World => Some(AssetKind::Splat),
      _ => None,
    }
  }

  fn media_class(self) -> &'static str {
    match self {
      Self::Object => "mesh",
      Self::World => "splat",
      Self::BackgroundChange | Self::VideoWatermark => "video",
      _ => "image",
    }
  }

  fn verb(self) -> &'static str {
    match self {
      Self::BackgroundRemoval => "Remove background",
      Self::BackgroundChange => "Change background",
      Self::Angles => "Generate angle",
      Self::Object => "Generate object",
      Self::World => "Generate world",
      Self::Canvas => "Edit image",
      _ => "Unavailable",
    }
  }
}

impl JobState {
  fn active(&self) -> bool {
    !matches!(self, Self::Done { .. } | Self::Failed(_))
  }
}

impl Input {
  fn media(&self) -> Option<&UploadedMedia> {
    if let InputState::Ready(media) = &self.state { Some(media) } else { None }
  }
}

pub(crate) struct PanelData {
  pub primary: String,
  pub reference: String,
  pub submit: String,
  pub notice: Option<String>,
  pub can_upload: bool,
  pub can_submit: bool,
  pub settings: Vec<view::SettingControl>,
}

pub(crate) struct CardData {
  pub key: String,
  pub title: String,
  pub status: String,
  pub image: Option<String>,
  pub available: bool,
}

pub(crate) fn next_id(next: &mut u64) -> u64 {
  *next = next.wrapping_add(1);
  *next
}

fn asset_index(kind: AssetKind) -> usize {
  if kind == AssetKind::Mesh { 0 } else { 1 }
}

pub(crate) fn extension(url: &str) -> Option<String> {
  let url = url::Url::parse(url).ok()?;
  let (_, ext) = url.path_segments()?.next_back()?.rsplit_once('.')?;
  (!ext.is_empty() && ext.len() <= 8 && ext.bytes().all(|ch| ch.is_ascii_alphanumeric()))
    .then(|| ext.to_ascii_lowercase())
}

fn input_label(inputs: &[Input]) -> String {
  match inputs {
    [] => String::new(),
    [input] => {
      let marker = match input.state {
        InputState::Uploading => " · uploading…",
        InputState::Ready(_) => " · ready",
        InputState::Failed(_) => " · unavailable",
      };
      format!("{}{marker}", input.name)
    },
    others => {
      format!("{} / {} images uploaded", others.iter().filter(|input| input.media().is_some()).count(), others.len())
    },
  }
}
