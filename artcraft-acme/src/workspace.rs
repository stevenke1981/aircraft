//! Owns the core connection and the application state projected from its events.

use std::array;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use acme_core::{ImageKey, Rgba8Image};
use artcraft_core::backend::canvas::CanvasRequest;
use artcraft_core::backend::media_cache::{Lookup, MediaCache};
use artcraft_core::backend::tools::{FailedRequest, ToolEvent};
use artcraft_core::backend::wire::{Job, MediaFile, SessionUser};
use artcraft_core::backend::{Backend, Event, Modality};
use artcraft_core::feed::store::{FeedNotice, FeedStore};
use artcraft_core::feed::types::{FeedItem, MediaKind};
use artcraft_core::repaint::RepaintHandle;
use serde_json::{Map, Value};
use url::Url;

use crate::catalog::{CatalogModel, CatalogStatus, Generation};
use crate::mock::{self, MockViewModel};
use crate::paint::Cloud;
use crate::server_tools::{self, Completed, ServerTools, Setting, Tool};
use crate::server_tools::view::{JobCard, Panel};
use crate::shell::Page;
use crate::ui::{Node, Toast};
use crate::view_model::{CreationViewModel, Media};

#[cfg(test)]
mod tests;

const JOB_POLL: Duration = Duration::from_secs(5);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(65);
const PROMPT_WAIT: Duration = Duration::from_secs(20);
const DEVICE_CHECK: Duration = Duration::from_millis(200);
const FIRST_MEDIA_IMAGE_ID: u64 = 1 << 61;

pub(crate) struct Workspace {
  models: Models,
  maybe_connection: Option<Connection>,
  tools: ServerTools,
  assets_3d: HashMap<String, &'static str>,
  asset_covers: HashMap<String, String>,
  pub account: Account,
  pub maybe_credits: Option<u64>,
  pub login: LoginStatus,
  pub maybe_notice: Option<Toast>,
  galleries: [Gallery; 4],
  quotes: [Option<Quote>; 3],
  submitting: [bool; 3],
  next_request: u64,
  maybe_job_poll: Option<Instant>,
  jobs_pending: bool,
  job_feeds_started: [bool; 3],
  maybe_deferred_jobs: Option<Vec<Job>>,
  pub maybe_jobs_error: Option<&'static str>,
  batches: HashMap<String, (Media, Instant)>,
  prompts: HashMap<String, PromptStatus>,
  deleted: HashSet<String>,
  maybe_deleting: Option<(String, Instant)>,
  maybe_downloading: Option<PathBuf>,
  #[cfg(test)]
  requests: Vec<Request>,
}

pub(crate) enum Account {
  Checking,
  SignedOut,
  SignedIn(SessionUser),
}

pub(crate) enum LoginStatus {
  Idle,
  Password,
  Browser(Option<Approval>),
  Failed(String),
}

pub(crate) struct Approval {
  pub code: String,
  pub url: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum GalleryId {
  Create(Media),
  Library,
}

#[derive(Default)]
pub(crate) struct Gallery {
  pub store: FeedStore,
  pub offset: usize,
  pub maybe_error: Option<String>,
  maybe_request: Option<LibraryRequest>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Price {
  Loading,
  Credits(u64),
  Unavailable,
}

pub(crate) enum Thumbnail {
  Ready(Rgba8Image),
  Loading,
  Unavailable,
}

enum PromptStatus {
  Loading(Instant),
  Ready(String),
  Unavailable,
}

enum Models {
  Live(Box<CatalogModel>),
  Mock(Box<MockViewModel>),
}

struct Connection {
  backend: Backend,
  cache: MediaCache<Option<Rgba8Image>>,
  next_texture: u64,
}

struct Quote {
  key: String,
  fields: Map<String, Value>,
  price: Price,
}

struct LibraryRequest {
  key: String,
  page: u32,
  maybe_advance_to: Option<usize>,
}

enum Request {
  RefreshSession,
  Password(String, String),
  Browser,
  Models(Media),
  Estimate(Media, String, Map<String, Value>),
  Generate(Media, Generation),
  Jobs,
  Page(GalleryId, String, String, u32),
  Batch(String, String),
  Prompt(String),
  Delete(String),
  Download(String, PathBuf),
  Tool(server_tools::Request),
}

impl Workspace {
  pub fn online(repaint: RepaintHandle) -> Self {
    let mut backend = Backend::new(repaint.clone());
    backend.enable_tool_failures();
    let fal_connected = backend.accounts().fal_key_hint().is_some();
    let cache = MediaCache::new(backend.runtime(), backend.http(), repaint);
    let mut state = Self::new(
      Models::Live(Box::default()),
      Some(Connection { backend, cache, next_texture: FIRST_MEDIA_IMAGE_ID }),
      Account::Checking,
    );
    state.tools.fal_connected = fal_connected;
    state.send(Request::RefreshSession);
    for media in Media::ALL {
      state.send(Request::Models(media));
    }
    state
  }

  pub fn mock() -> Self {
    let mut workspace = Self::new(Models::Mock(Box::new(MockViewModel::new())), None, Account::SignedOut);
    workspace.tools.mock(Instant::now(), &mut workspace.next_request);
    workspace.gallery_mut(GalleryId::Library).store.items = mock::library();
    let (pending, failed) = mock::jobs();
    let store = &mut workspace.gallery_mut(GalleryId::Create(Media::Image)).store;
    store.pending.push(pending);
    store.failed.push(failed);
    store.items = mock::library().into_iter().filter(|item| item.kind == MediaKind::Image).collect();
    workspace
  }

  #[cfg(test)]
  pub fn from_events(events: impl IntoIterator<Item = Event>) -> Self {
    let mut workspace = Self::new(Models::Live(Box::default()), None, Account::Checking);
    let now = Instant::now();
    for event in events {
      workspace.apply_event(event, now);
    }
    workspace
  }

  pub fn model(&self) -> &dyn CreationViewModel {
    match &self.models {
      Models::Live(model) => model.as_ref(),
      Models::Mock(model) => model.as_ref(),
    }
  }

  pub fn model_mut(&mut self) -> &mut dyn CreationViewModel {
    match &mut self.models {
      Models::Live(model) => model.as_mut(),
      Models::Mock(model) => model.as_mut(),
    }
  }

  pub fn is_mock(&self) -> bool {
    matches!(self.models, Models::Mock(_))
  }

  pub fn can_read_media(&self) -> bool {
    self.is_mock() || matches!(self.account, Account::SignedIn(_))
  }

  pub fn catalog_status(&self, media: Media) -> Option<&CatalogStatus> {
    match &self.models {
      Models::Live(model) => Some(model.status(media)),
      Models::Mock(_) => None,
    }
  }

  pub fn generate_problem(&self, media: Media) -> Option<&'static str> {
    match &self.models {
      Models::Live(model) => model.generate_problem(media),
      Models::Mock(model) => model.draft(media).prompt.trim().is_empty().then_some("Add a prompt before generating."),
    }
  }

  pub fn prompt_limit(&self, media: Media) -> Option<usize> {
    match &self.models {
      Models::Live(model) => model.limit(media),
      Models::Mock(_) => None,
    }
  }

  pub fn price(&self, media: Media) -> Option<Price> {
    self.quotes[media.index()].as_ref().map(|quote| quote.price)
  }

  pub fn submitting(&self, media: Media) -> bool {
    self.submitting[media.index()]
  }

  pub fn gallery(&self, id: GalleryId) -> &Gallery {
    &self.galleries[id.index()]
  }

  pub fn gallery_mut(&mut self, id: GalleryId) -> &mut Gallery {
    &mut self.galleries[id.index()]
  }

  pub fn item(&self, id: GalleryId, token: &str) -> Option<&FeedItem> {
    self.can_read_media().then_some(self.gallery(id))?.store.find(token)
  }

  pub fn asset_kind(&self, token: &str) -> Option<&'static str> {
    self.assets_3d.get(token).copied()
  }

  pub fn tool_view(&mut self, tool: Tool, width: f32, height: f32) -> Node {
    let data = self.tools.panel(tool, matches!(self.account, Account::SignedIn(_)), self.is_mock());
    let jobs = self.tools.cards(tool).into_iter().map(|card| self.tool_job_card(tool, card)).collect();
    server_tools::view::view(
      tool,
      Panel {
        primary: &data.primary,
        reference: &data.reference,
        prompt: self.tools.prompt(tool),
        prompt_supported: self.tools.prompt_supported(tool),
        submit: &data.submit,
        can_submit: data.can_submit,
        can_upload: data.can_upload,
        settings: data.settings,
        notice: data.notice.as_deref(),
        jobs,
      },
      width,
      height,
    )
  }

  pub fn canvas_cloud(&mut self) -> Cloud {
    let notice = if self.is_mock() {
      Some("Cloud editing is unavailable in mock mode.")
    } else {
      match self.account {
        Account::Checking => Some("Checking session…"),
        Account::SignedOut => Some("Sign in to run cloud edits."),
        Account::SignedIn(_) => None,
      }
    };
    Cloud {
      can_submit: self.can_submit_canvas(),
      notice,
      job: self.tools.cards(Tool::Canvas).into_iter().next().map(|card| self.tool_job_card(Tool::Canvas, card)),
    }
  }

  pub fn can_submit_canvas(&self) -> bool {
    !self.is_mock() && matches!(self.account, Account::SignedIn(_)) && !self.tools.busy(Tool::Canvas)
  }

  pub fn submit_canvas(&mut self, request: CanvasRequest, now: Instant) {
    if self.can_submit_canvas()
      && let Some(request) = self.tools.submit_canvas(request, now, &mut self.next_request)
    {
      self.tool_requests([request]);
    }
  }

  fn tool_job_card(&mut self, tool: Tool, card: server_tools::CardData) -> JobCard {
    JobCard {
      thumbnail: if self.is_mock() {
        self
          .tools
          .output(tool, &card.key)
          .and_then(|file| self.gallery(GalleryId::Library).store.find(&file.token))
          .and_then(mock::thumbnail)
          .map(Thumbnail::Ready)
      } else {
        card.image.as_deref().map(|url| self.thumbnail_url(Some(url)))
      },
      token: card.key,
      label: card.title,
      status: card.status,
      can_open: card.available,
      can_download: card.available && self.maybe_downloading.is_none(),
    }
  }

  pub fn tool_prompt(&self, tool: Tool) -> &str {
    self.tools.prompt(tool)
  }

  pub fn set_tool_prompt(&mut self, tool: Tool, text: String) {
    self.tools.set_prompt(tool, text);
  }

  pub fn tool_upload_limit(&self, tool: Tool) -> usize {
    self.tools.max_inputs(tool)
  }

  pub fn tool_select_files(&mut self, tool: Tool, secondary: bool, paths: Vec<PathBuf>) {
    let mocking = self.is_mock();
    if !self.can_read_media() {
      return;
    }
    let requests = self.tools.choose_files(tool, secondary, paths, mocking, &mut self.next_request);
    self.tool_requests(requests);
  }

  pub fn tool_setting(&mut self, tool: Tool, setting: Setting) {
    if let Some(connection) = &self.maybe_connection {
      self.tools.fal_connected = connection.backend.accounts().fal_key_hint().is_some();
    }
    self.tools.settings(tool, setting);
  }

  pub fn tool_submit(&mut self, tool: Tool, now: Instant) {
    if matches!(self.account, Account::SignedIn(_))
      && let Some(request) = self.tools.submit(tool, now, &mut self.next_request)
    {
      self.tool_requests([request]);
    }
  }

  pub fn tool_output(&self, tool: Tool, key: &str) -> Option<&MediaFile> {
    self.tools.output(tool, key).filter(|file| is_http_url(&file.media_links.cdn_url))
  }

  pub fn save_tool_output(&mut self, tool: Tool, key: &str, path: PathBuf) {
    if self.maybe_downloading.is_none()
      && let Some(output) = self.tool_output(tool, key)
    {
      let url = output.media_links.cdn_url.clone();
      self.maybe_downloading = Some(path.clone());
      self.send(Request::Download(url, path));
    }
  }

  pub fn thumbnail(&mut self, item: &FeedItem) -> Thumbnail {
    if self.is_mock() {
      return mock::thumbnail(item).map_or(Thumbnail::Unavailable, Thumbnail::Ready);
    }
    if self.asset_kind(&item.token).is_some() {
      let cover = self.asset_covers.get(&item.token).cloned();
      return self.thumbnail_url(cover.as_deref());
    }
    let maybe_url = item
      .thumbnail
      .as_deref()
      .or_else(|| (item.kind == MediaKind::Image).then_some(item.full_url.as_str()));
    self.thumbnail_url(maybe_url)
  }

  pub fn thumbnail_url(&mut self, maybe_url: Option<&str>) -> Thumbnail {
    let Some(url) = maybe_url.filter(|url| is_http_url(url)) else {
      return Thumbnail::Unavailable;
    };
    let Some(connection) = self.maybe_connection.as_mut() else {
      return Thumbnail::Unavailable;
    };
    match connection.cache.get(url) {
      Lookup::Ready(Some(texture)) => Thumbnail::Ready(texture),
      Lookup::Loading => Thumbnail::Loading,
      Lookup::Failed | Lookup::Ready(None) => Thumbnail::Unavailable,
    }
  }

  /// Runs on the UI thread before layout. Async API and image decoding live in core.
  pub fn frame(&mut self, page: Page, now: Instant) {
    let events = self.maybe_connection.as_ref().map_or_else(Vec::new, |connection| connection.backend.drain());
    let mut provider_results = Vec::new();
    for event in events {
      // The worker can complete a direct fal job before the UI drains its submit reply.
      if matches!(event, Event::ProviderJobFinished { .. } | Event::ProviderJobFailed { .. }) {
        provider_results.push(event);
      } else {
        self.apply_event(event, now);
      }
    }
    let tool_events = self
      .maybe_connection
      .as_ref()
      .map_or_else(Vec::new, |connection| connection.backend.drain_tool_events());
    for event in tool_events {
      self.apply_tool_event(event, now);
    }
    for event in provider_results {
      self.apply_event(event, now);
    }
    if let Some(connection) = &mut self.maybe_connection {
      connection.cache.poll(|_, image| {
        let id = connection.next_texture;
        connection.next_texture = connection.next_texture.wrapping_add(1);
        let (width, height) = image.dimensions();
        Rgba8Image::new(ImageKey::new(id), 0, width, height, image.into_raw()).ok()
      });
    }
    self.expire_requests(now);
    if !self.is_mock() {
      let tool = match page {
        Page::Server(tool) => Some(tool),
        _ => None,
      };
      let requests =
        self.tools.frame(tool, matches!(self.account, Account::SignedIn(_)), now, &mut self.next_request);
      self.tool_requests(requests);
    }
    if !matches!(self.account, Account::SignedIn(_)) {
      return;
    }
    if self.maybe_job_poll.is_some_and(|due| due <= now) {
      if self.jobs_pending {
        self.maybe_jobs_error = Some("Job status could not be refreshed. Retrying…");
      }
      self.jobs_pending = true;
      self.maybe_job_poll = Some(now + REQUEST_TIMEOUT);
      self.send(Request::Jobs);
    }
    if let Some(gallery) = GalleryId::for_page(page)
      && !self.gallery(gallery).store.library_started()
    {
      self.load_more(gallery, None);
    }
    if let Page::Create(media) = page {
      self.request_price(media);
    }
  }

  pub fn deadline(&self, now: Instant) -> Option<Instant> {
    // Some core operations emit intermediate state before the final repaint.
    let in_flight = (matches!(self.account, Account::Checking)
      || self.login.busy()
      || self.submitting.iter().any(|active| *active))
    .then_some(now + DEVICE_CHECK);
    in_flight
      .into_iter()
      .chain(self.maybe_job_poll)
      .chain(self.maybe_deleting.as_ref().map(|(_, deadline)| *deadline))
      .chain(self.batches.values().map(|(_, deadline)| *deadline))
      .chain(
        self
          .prompts
          .values()
          .filter_map(|status| if let PromptStatus::Loading(deadline) = status { Some(*deadline) } else { None }),
      )
      .min()
  }

  pub fn retry_models(&mut self, media: Media) {
    if let Models::Live(model) = &mut self.models {
      model.loading(media);
      self.send(Request::Models(media));
    }
  }

  pub fn retry_price(&mut self, media: Media) {
    self.quotes[media.index()] = None;
    self.request_price(media);
  }

  pub fn sign_in_password(&mut self, username: String, password: String) {
    if self.is_mock() {
      self.login = LoginStatus::Failed("Mock mode does not contact the sign-in service.".into());
      return;
    }
    if !matches!(self.account, Account::SignedOut) || self.login.busy() {
      return;
    }
    if username.trim().is_empty() || password.is_empty() {
      self.login = LoginStatus::Failed("Enter your username or email and password.".into());
      return;
    }
    self.login = LoginStatus::Password;
    self.send(Request::Password(username.trim().to_owned(), password));
  }

  pub fn sign_in_browser(&mut self) {
    if self.is_mock() {
      self.login = LoginStatus::Failed("Mock mode does not open a browser or start sign-in.".into());
    } else if matches!(self.account, Account::SignedOut) && !self.login.busy() {
      self.login = LoginStatus::Browser(None);
      self.send(Request::Browser);
    }
  }

  pub fn generate(&mut self, media: Media) {
    if let Models::Mock(model) = &self.models {
      match model.generate(media) {
        Ok(message) => self.notify(message, false),
        Err(message) => self.notify(message, true),
      }
      return;
    }
    if !matches!(self.account, Account::SignedIn(_)) || self.submitting(media) {
      return;
    }
    if let Models::Live(model) = &self.models {
      match model.generate(media) {
        Ok(request) => {
          self.submitting[media.index()] = true;
          self.send(Request::Generate(media, request));
        },
        Err(reason) => self.notify(reason, true),
      }
    }
  }

  pub fn load_more(&mut self, id: GalleryId, maybe_advance_to: Option<usize>) {
    let Account::SignedIn(user) = &self.account else {
      return;
    };
    if user.username.is_empty() {
      self.gallery_mut(id).maybe_error = Some("The account has no username for loading media.".into());
      return;
    }
    let username = user.username.clone();
    let key = self.request_key();
    let gallery = self.gallery_mut(id);
    let Some(page) = gallery.store.next_library_page() else {
      return;
    };
    gallery.maybe_error = None;
    gallery.maybe_request = Some(LibraryRequest { key: key.clone(), page, maybe_advance_to });
    self.send(Request::Page(id, key, username, page));
  }

  pub fn request_prompt(&mut self, gallery: GalleryId, token: &str, now: Instant) {
    let Some(prompt) = self.item(gallery, token).and_then(|item| item.prompt_token.clone()) else {
      return;
    };
    if self.prompts.contains_key(&prompt) || self.is_mock() {
      return;
    }
    self.prompts.insert(prompt.clone(), PromptStatus::Loading(now + PROMPT_WAIT));
    self.send(Request::Prompt(prompt));
  }

  pub fn prompt(&self, item: &FeedItem) -> Option<&str> {
    if self.is_mock() {
      return mock::prompt(item);
    }
    match self.prompts.get(item.prompt_token.as_ref()?)? {
      PromptStatus::Ready(prompt) => Some(prompt),
      _ => None,
    }
  }

  pub fn prompt_status(&self, item: &FeedItem) -> &'static str {
    match item.prompt_token.as_ref().and_then(|token| self.prompts.get(token)) {
      Some(PromptStatus::Loading(_)) => "Loading prompt…",
      _ => "Prompt unavailable for this file.",
    }
  }

  pub fn deleting(&self) -> bool {
    self.maybe_deleting.is_some()
  }

  pub fn delete(&mut self, id: GalleryId, token: String, now: Instant) {
    if self.item(id, &token).is_none() || self.deleting() {
      return;
    }
    if self.is_mock() {
      self.remove_media(&token);
      self.notify("Mock item removed from this preview.", false);
    } else {
      self.maybe_deleting = Some((token.clone(), now + REQUEST_TIMEOUT));
      self.send(Request::Delete(token));
    }
  }

  pub fn can_download(&self, item: &FeedItem) -> bool {
    self.download_status(item).is_none()
  }

  pub fn download_status(&self, item: &FeedItem) -> Option<&'static str> {
    if self.is_mock() {
      Some("Downloads require live mode.")
    } else if self.maybe_downloading.is_some() {
      Some("Downloading file…")
    } else if !is_http_url(&item.full_url) {
      Some("Original file unavailable.")
    } else {
      None
    }
  }

  pub fn download(&mut self, id: GalleryId, token: &str, path: PathBuf) {
    if let Some(item) = self.item(id, token).filter(|item| self.can_download(item)) {
      let url = item.full_url.clone();
      self.maybe_downloading = Some(path.clone());
      self.send(Request::Download(url, path));
    }
  }

  fn new(models: Models, maybe_connection: Option<Connection>, account: Account) -> Self {
    Self {
      models,
      maybe_connection,
      tools: ServerTools::new(),
      assets_3d: HashMap::new(),
      asset_covers: HashMap::new(),
      account,
      maybe_credits: None,
      login: LoginStatus::Idle,
      maybe_notice: None,
      galleries: array::from_fn(|_| Gallery::default()),
      quotes: array::from_fn(|_| None),
      submitting: [false; 3],
      next_request: 0,
      maybe_job_poll: None,
      jobs_pending: false,
      maybe_jobs_error: None,
      job_feeds_started: [false; 3],
      maybe_deferred_jobs: None,
      batches: HashMap::new(),
      prompts: HashMap::new(),
      deleted: HashSet::new(),
      maybe_deleting: None,
      maybe_downloading: None,
      #[cfg(test)]
      requests: Vec::new(),
    }
  }

  fn apply_event(&mut self, event: Event, now: Instant) {
    match event {
      Event::Session(maybe_user) => self.apply_session(maybe_user, now),
      Event::LoginFailed(message) if self.login.busy() => self.login = LoginStatus::Failed(message),
      Event::DeviceLogin { url, code } if matches!(self.login, LoginStatus::Browser(_)) => {
        self.login = LoginStatus::Browser(Some(Approval { code, url }));
      },
      Event::Credits(credits) if self.can_read_media() => self.maybe_credits = Some(credits),
      Event::Models(modality, data) => {
        if let Models::Live(model) = &mut self.models {
          model.apply(modality.into(), data);
        }
      },
      Event::Cost { key, credits } => {
        if let Some(quote) = self.quotes.iter_mut().flatten().find(|quote| quote.key == key) {
          quote.price = credits.map_or(Price::Unavailable, Price::Credits);
        }
      },
      Event::Enqueued { modality, job_tokens, meta } if self.can_read_media() => {
        let media = Media::from(modality);
        self.submitting[media.index()] = false;
        if let Models::Live(model) = &self.models {
          let store = &mut self.galleries[GalleryId::Create(media).index()].store;
          store.add_enqueued(media.into(), &job_tokens, &meta, model.core());
          store.last_viewed = None;
          self.galleries[media.index()].offset = 0;
        }
        self.notify("Generation queued.", false);
        self.flush_job_baseline(media, now);
      },
      Event::EnqueueFailed { modality, message, .. } => {
        let media = Media::from(modality);
        self.submitting[media.index()] = false;
        self.notify(message, true);
        self.flush_job_baseline(media, now);
      },
      Event::Uploaded { ref_id, result } => {
        self.tools.uploaded(ref_id, result);
      },
      Event::Jobs(jobs) if self.can_read_media() => {
        let tool_requests = self.tools.poll_jobs(&jobs, now);
        self.tool_requests(tool_requests);
        self.apply_jobs(jobs, now);
      },
      Event::ProviderJobFinished { job_id, batch_token } => {
        if let Some(request) = self.tools.fal_finished(job_id, batch_token, now) {
          self.tool_requests([request]);
        }
      },
      Event::ProviderJobFailed { job_id, reason } => {
        self.tools.fal_failed(&job_id, reason);
      },
      Event::LibraryPage { key, page, items, total_pages } => self.apply_page(&key, page, &items, total_pages),
      Event::LibraryFailed { key, message } => {
        if let Some(gallery) = self.galleries.iter_mut().find(|gallery| gallery.request_matches(&key)) {
          gallery.store.library_failed();
          // The core's first page starts with has_more=false. Preserve a retry after failure.
          gallery.store.has_more = true;
          gallery.maybe_request = None;
          gallery.maybe_error = Some(message);
        }
      },
      Event::Batch { job_token, items } => {
        if let Some(done) = self.tools.batch(&job_token, &items) {
          self.tool_completed(done);
        }
        if let Some((media, _)) = self.batches.remove(&job_token) {
          let visible: Vec<_> = items.into_iter().filter(|item| !self.deleted.contains(&item.token)).collect();
          self.gallery_mut(GalleryId::Create(media)).store.apply_batch(media.into(), &visible);
        }
      },
      Event::Prompt(prompt) => {
        if let Some(status) = self.prompts.get_mut(&prompt.token) {
          *status = prompt
            .maybe_positive_prompt
            .filter(|value| !value.trim().is_empty())
            .map_or(PromptStatus::Unavailable, PromptStatus::Ready);
        }
      },
      Event::Deleted(token) => {
        self.maybe_deleting = None;
        self.remove_media(&token);
      },
      Event::Saved(path) => {
        self.maybe_downloading = None;
        let name = path.file_name().and_then(|name| name.to_str()).unwrap_or("file");
        self.notify(format!("Downloaded {name}"), false);
      },
      Event::Toast { error, message } => self.notify(message, error),
      Event::ProviderSetupNeeded(_) => self.notify("Direct provider setup is unavailable in this app.", true),
      _ => {},
    }
  }

  fn apply_session(&mut self, maybe_user: Option<SessionUser>, now: Instant) {
    let previous = match &self.account {
      Account::SignedIn(user) => Some(user.username.as_str()),
      _ => None,
    };
    if previous != maybe_user.as_ref().map(|user| user.username.as_str()) {
      self.tools.reset_session();
      self.assets_3d.clear();
      self.asset_covers.clear();
      self.galleries = array::from_fn(|_| Gallery::default());
      self.quotes = array::from_fn(|_| None);
      self.submitting = [false; 3];
      self.maybe_credits = None;
      self.batches.clear();
      self.prompts.clear();
      self.deleted.clear();
      self.maybe_deleting = None;
      self.maybe_downloading = None;
      self.jobs_pending = false;
      self.job_feeds_started = [false; 3];
      self.maybe_deferred_jobs = None;
      self.maybe_jobs_error = None;
    }
    if let Some(user) = maybe_user {
      if !matches!(self.account, Account::SignedIn(_))
        && let Some(connection) = &self.maybe_connection
      {
        self.tools.restore_fal(connection.backend.provider_jobs(), now, &mut self.next_request);
      }
      self.account = Account::SignedIn(user);
      self.login = LoginStatus::Idle;
      self.maybe_job_poll = Some(now);
    } else {
      self.account = Account::SignedOut;
      self.maybe_job_poll = None;
      if self.login.busy() {
        self.login = LoginStatus::Failed("Sign-in did not return an account.".into());
      }
    }
  }

  fn apply_tool_event(&mut self, event: ToolEvent, now: Instant) {
    if let ToolEvent::Failed { request, message } = event {
      self.apply_request_failure(request, message, now);
      return;
    }
    let (requests, completed) = self.tools.tool_event(event, now, &mut self.next_request);
    self.tool_requests(requests);
    if let Some(done) = completed {
      self.tool_completed(done);
    }
  }

  fn apply_request_failure(&mut self, request: FailedRequest, message: String, now: Instant) {
    match request {
      FailedRequest::Poll if self.jobs_pending => {
        self.maybe_jobs_error = Some("Job status could not be refreshed. Retrying…");
        self.jobs_pending = false;
        self.maybe_job_poll = Some(now + JOB_POLL);
        self.notify(message, true);
      },
      FailedRequest::Batch(token) => {
        if self.batches.remove(&token).is_some() || self.tools.fal_failed(&token, message.clone()) {
          self.notify(message, true);
        }
      },
      FailedRequest::Prompt(token) => {
        if let Some(status) = self.prompts.get_mut(&token) {
          *status = PromptStatus::Unavailable;
          self.notify(message, true);
        }
      },
      FailedRequest::Delete(token) if self.maybe_deleting.as_ref().is_some_and(|(pending, _)| pending == &token) => {
        self.maybe_deleting = None;
        self.notify(message, true);
      },
      FailedRequest::Download(path) if self.maybe_downloading.as_ref() == Some(&path) => {
        self.maybe_downloading = None;
        self.notify(message, true);
      },
      _ => {},
    }
  }

  fn tool_completed(&mut self, done: Completed) {
    if self.deleted.contains(&done.file.token) {
      return;
    }
    let kind = match done.file.media_class.as_deref() {
      Some("video") => MediaKind::Video,
      _ => MediaKind::Image,
    };
    if let Some(label) = asset_label(&done.file) {
      self.assets_3d.insert(done.file.token.clone(), label);
      if let Some(cover) = done.cover {
        self.asset_covers.insert(done.file.token.clone(), cover);
      }
    }
    self.gallery_mut(GalleryId::Library).store.apply_batch(kind, std::slice::from_ref(&done.file));
    let label = if done.tool == Tool::Canvas { "Canvas edit" } else { done.tool.label() };
    self.notify(format!("{label} result is ready."), false);
  }

  fn apply_jobs(&mut self, jobs: Vec<Job>, now: Instant) {
    self.jobs_pending = false;
    self.maybe_job_poll = Some(now + JOB_POLL);
    self.maybe_jobs_error = None;
    // An initial poll can see a fast job before its enqueue reply reaches the UI. Wait for
    // that reply before categorizing the first snapshot as history in that modality.
    for media in Media::ALL {
      if !self.waiting_for_job_baseline(media) {
        self.apply_job_feed(media, &jobs, now);
      }
    }
    self.maybe_deferred_jobs =
      Media::ALL.into_iter().any(|media| self.waiting_for_job_baseline(media)).then_some(jobs);
  }

  fn flush_job_baseline(&mut self, media: Media, now: Instant) {
    if !self.job_feeds_started[media.index()]
      && let Some(jobs) = self.maybe_deferred_jobs.take()
    {
      self.apply_job_feed(media, &jobs, now);
      if Media::ALL.into_iter().any(|other| self.waiting_for_job_baseline(other)) {
        self.maybe_deferred_jobs = Some(jobs);
      }
    }
  }

  fn waiting_for_job_baseline(&self, media: Media) -> bool {
    !self.job_feeds_started[media.index()] && self.submitting(media)
  }

  fn apply_job_feed(&mut self, media: Media, jobs: &[Job], now: Instant) {
    let Models::Live(model) = &self.models else {
      return;
    };
    let index = media.index();
    let store = &mut self.galleries[index].store;
    if !self.job_feeds_started[index] && !store.pending.is_empty() {
      // FeedStore suppresses already finished jobs in the baseline. Leave files queued by
      // this app out of that baseline so their results are announced and batches expand.
      let historical = jobs
        .iter()
        .filter(|job| !store.pending.iter().any(|pending| pending.job_token == job.job_token))
        .cloned()
        .collect::<Vec<_>>();
      store.apply_jobs(media.into(), &historical, model.core());
    }
    self.job_feeds_started[index] = true;
    let notices = store.apply_jobs(media.into(), jobs, model.core());
    store.items.retain(|item| !self.deleted.contains(&item.token));
    for notice in notices {
      match notice {
        FeedNotice::Completed => self.notify(format!("{} generation complete.", media.label()), false),
        FeedNotice::Failed(reason) => self.notify(reason, true),
        FeedNotice::LoadBatch { job_token, batch_token } => {
          self.batches.insert(job_token.clone(), (media, now + REQUEST_TIMEOUT));
          self.send(Request::Batch(job_token, batch_token));
        },
      }
    }
  }

  fn apply_page(&mut self, key: &str, page: u32, items: &[MediaFile], total_pages: u32) {
    let Some(id) = GalleryId::ALL.into_iter().find(|id| self.gallery(*id).request_matches(key)) else {
      return;
    };
    let visible: Vec<_> = items.iter().filter(|item| !self.deleted.contains(&item.token)).cloned().collect();
    if id == GalleryId::Library && self.gallery(id).maybe_request.as_ref().is_some_and(|r| r.page == page) {
      self
        .assets_3d
        .extend(visible.iter().filter_map(|file| Some((file.token.clone(), asset_label(file)?))));
    }
    let gallery = self.gallery_mut(id);
    let Some(request) = gallery.maybe_request.as_ref().filter(|request| request.page == page) else {
      return;
    };
    let maybe_advance_to = request.maybe_advance_to;
    gallery.store.apply_library_page(id.kind(), page, &visible, total_pages);
    gallery.maybe_request = None;
    if let Some(offset) = maybe_advance_to.filter(|offset| *offset < gallery.total()) {
      gallery.offset = offset;
    }
  }

  fn request_price(&mut self, media: Media) {
    if !matches!(self.account, Account::SignedIn(_)) {
      return;
    }
    let fields = match &self.models {
      Models::Live(model) => model.estimate_fields(media),
      Models::Mock(_) => None,
    };
    let Some(fields) = fields else {
      self.quotes[media.index()] = None;
      return;
    };
    if self.quotes[media.index()].as_ref().is_some_and(|quote| quote.fields == fields) {
      return;
    }
    let key = self.request_key();
    self.quotes[media.index()] = Some(Quote { key: key.clone(), fields: fields.clone(), price: Price::Loading });
    self.send(Request::Estimate(media, key, fields));
  }

  fn request_key(&mut self) -> String {
    self.next_request = self.next_request.wrapping_add(1);
    self.next_request.to_string()
  }

  fn remove_media(&mut self, token: &str) {
    self.deleted.insert(token.to_owned());
    self.assets_3d.remove(token);
    self.asset_covers.remove(token);
    self.tools.delete(token);
    for gallery in &mut self.galleries {
      gallery.store.remove_item(token);
    }
  }

  fn expire_requests(&mut self, now: Instant) {
    for status in self.prompts.values_mut() {
      if matches!(status, PromptStatus::Loading(deadline) if *deadline <= now) {
        *status = PromptStatus::Unavailable;
      }
    }
    let pending = self.batches.len();
    self.batches.retain(|_, (_, deadline)| *deadline > now);
    if self.batches.len() < pending {
      self.notify("Additional batch files could not be loaded. Check Library for the full batch.", true);
    }
    if self.maybe_deleting.as_ref().is_some_and(|(_, deadline)| *deadline <= now) {
      self.maybe_deleting = None;
      self.notify("ArtCraft didn’t confirm deletion. Check Library before retrying.", true);
    }
  }

  fn notify(&mut self, text: impl Into<String>, error: bool) {
    if error || self.maybe_notice.as_ref().is_none_or(|notice| !notice.error) {
      self.maybe_notice = Some(Toast { text: text.into(), error });
    }
  }

  fn send(&mut self, request: Request) {
    let Some(connection) = &self.maybe_connection else {
      #[cfg(test)]
      self.requests.push(request);
      return;
    };
    let backend = &connection.backend;
    match request {
      Request::RefreshSession => backend.refresh_session(),
      Request::Password(user, secret) => backend.login_with_password(user, secret),
      Request::Browser => backend.login_with_browser(),
      Request::Models(media) => backend.load_models(Modality::from(MediaKind::from(media))),
      Request::Estimate(media, key, fields) => {
        backend.estimate_cost(Modality::from(MediaKind::from(media)), key, fields)
      },
      Request::Generate(media, request) => {
        backend.generate(Modality::from(MediaKind::from(media)), request.fields, request.meta)
      },
      Request::Jobs => backend.poll_jobs(),
      Request::Page(id, key, user, page) => backend.load_library(key, user, id.classes(), page),
      Request::Batch(job, batch) => backend.load_batch(job, batch),
      Request::Prompt(token) => backend.load_prompt(token),
      Request::Delete(token) => backend.delete_media(token),
      Request::Download(url, path) => backend.save_url(url, path),
      Request::Tool(request) => match request {
        server_tools::Request::Upload(id, kind, path) => backend.upload_file(id, kind, path),
        server_tools::Request::Models(kind) => backend.load_asset_models(kind),
        server_tools::Request::Estimate(id, request) => backend.estimate_tool(id, request),
        server_tools::Request::Submit(id, request) => backend.submit_tool(id, request),
        server_tools::Request::Canvas(id, request) => backend.submit_canvas(id, request),
        server_tools::Request::Asset(id, token) => backend.load_tool_asset(id, token),
        server_tools::Request::Batch(id, batch) => backend.load_batch(id, batch),
      },
    }
  }

  fn tool_requests(&mut self, requests: impl IntoIterator<Item = server_tools::Request>) {
    for request in requests {
      self.send(Request::Tool(request));
    }
  }
}

impl LoginStatus {
  pub fn busy(&self) -> bool {
    matches!(self, Self::Password | Self::Browser(_))
  }
}

impl Gallery {
  pub fn total(&self) -> usize {
    self.store.items.len() + self.store.pending.len() + self.store.failed.len()
  }

  fn request_matches(&self, key: &str) -> bool {
    self.maybe_request.as_ref().is_some_and(|request| request.key == key)
  }
}

impl GalleryId {
  const ALL: [Self; 4] =
    [Self::Create(Media::Image), Self::Create(Media::Video), Self::Create(Media::Audio), Self::Library];

  pub fn for_page(page: Page) -> Option<Self> {
    match page {
      Page::Create(media) => Some(Self::Create(media)),
      Page::Library => Some(Self::Library),
      _ => None,
    }
  }

  fn index(self) -> usize {
    match self {
      Self::Create(media) => media.index(),
      Self::Library => 3,
    }
  }

  fn kind(self) -> MediaKind {
    match self {
      Self::Create(media) => media.into(),
      Self::Library => MediaKind::Image,
    }
  }

  fn classes(self) -> &'static str {
    match self {
      Self::Create(Media::Image) => "image",
      Self::Create(Media::Video) => "video",
      Self::Create(Media::Audio) => "audio",
      Self::Library => "image,video,audio,mesh,splat,dimensional",
    }
  }
}

fn asset_label(file: &MediaFile) -> Option<&'static str> {
  match file.media_class.as_deref() {
    Some("mesh") => Some("3D object"),
    Some("splat") => Some("3D world"),
    Some("dimensional") if matches!(file.media_type.as_str(), "spz" | "ply" | "splat") => Some("3D world"),
    Some("dimensional") => Some("3D object"),
    _ => None,
  }
}

pub(crate) fn is_http_url(value: &str) -> bool {
  Url::parse(value).is_ok_and(|url| {
    matches!(url.scheme(), "https" | "http")
      && url.host().is_some()
      && url.username().is_empty()
      && url.password().is_none()
  })
}
