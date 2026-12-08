//! Background Stage asset loading and the decoded asset cache.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::Read;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, sync_channel};
use std::thread;
use std::time::Instant;

use artcraft_stage::asset::{DecodedAsset, MAX_GLB_BYTES, decode_glb};
use artcraft_stage::{AssetReference, NodeKind, StageDocument};

const CACHE_BYTES: usize = 192 * 1024 * 1024;
pub(super) const LIBRARY_UNAVAILABLE: &str = "Library GLB downloads are unavailable in this build.";
const EVICTED: &str = "The decoded model was evicted from the cache. Retry to reload it.";

pub(super) struct Assets {
  bindings: HashMap<String, Binding>,
  cache: HashMap<Source, Cached>,
  cache_bytes: usize,
  limit: usize,
  scene: u64,
  sequence: u64,
  clock: u64,
  library: Arc<dyn LibraryModelSource>,
  maybe_worker: Option<Worker>,
  maybe_active: Option<Request>,
}

/// The core adapter must enforce the limit while streaming, before returning bytes.
pub(super) trait LibraryModelSource: Send + Sync + 'static {
  fn load_glb(&self, token: &str, max_bytes: NonZeroUsize) -> Result<Arc<[u8]>, String>;
}

pub(super) enum Status<'a> {
  Loading,
  Ready,
  Failed(&'a str),
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
enum Source {
  Local(PathBuf),
  Library(String),
}

struct Binding {
  source: Source,
  state: LoadState,
}

enum LoadState {
  Queued,
  Pending(u64),
  Ready,
  Failed(String),
}

struct Cached {
  key: u64,
  data: Arc<DecodedAsset>,
  bytes: usize,
  used_at: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Request {
  scene: u64,
  number: u64,
  node: String,
  source: Source,
}

struct Reply {
  request: Request,
  result: Result<DecodedAsset, String>,
}

struct Worker {
  jobs: SyncSender<Request>,
  replies: Receiver<Reply>,
}

struct UnavailableLibrary;

impl Assets {
  pub fn new() -> Self {
    Self::with_source(Arc::new(UnavailableLibrary), CACHE_BYTES)
  }

  pub fn scene(&self) -> u64 {
    self.scene
  }

  pub fn replace_scene(&mut self, document: &StageDocument, directory: &Path) {
    self.scene = self.scene.wrapping_add(1);
    self.bindings.clear();
    self.cache.clear();
    self.cache_bytes = 0;
    self.sync(document, directory);
  }

  /// Reconcile bindings as soon as commands change scene membership or sources.
  pub fn sync(&mut self, document: &StageDocument, directory: &Path) {
    self.bindings.retain(|id, binding| {
      document
        .node(id)
        .and_then(|node| Source::for_kind(&node.kind, directory))
        .as_ref()
        == Some(&binding.source)
    });
    for node in document.nodes() {
      if let Some(source) = Source::for_kind(&node.kind, directory) {
        self.bindings.entry(node.id.clone()).or_insert_with(|| Binding {
          state: if self.cache.contains_key(&source) {
            LoadState::Ready
          } else {
            LoadState::Queued
          },
          source,
        });
      }
    }
  }

  pub fn status(&self, id: &str) -> Option<Status<'_>> {
    match &self.bindings.get(id)?.state {
      LoadState::Queued | LoadState::Pending(_) => Some(Status::Loading),
      LoadState::Ready => Some(Status::Ready),
      LoadState::Failed(error) => Some(Status::Failed(error)),
    }
  }

  pub fn model(&self, id: &str) -> Option<(u64, &DecodedAsset)> {
    self.cached_model(id).map(|cached| (cached.key, cached.data.as_ref()))
  }

  pub fn snapshot_model(&self, id: &str) -> Option<(u64, Arc<DecodedAsset>)> {
    self.cached_model(id).map(|cached| (cached.key, Arc::clone(&cached.data)))
  }

  fn cached_model(&self, id: &str) -> Option<&Cached> {
    let binding = self
      .bindings
      .get(id)
      .filter(|binding| matches!(binding.state, LoadState::Ready))?;
    self.cache.get(&binding.source)
  }

  pub fn model_for_render(&mut self, id: &str) -> Option<(u64, Arc<DecodedAsset>)> {
    let binding = self
      .bindings
      .get(id)
      .filter(|binding| matches!(binding.state, LoadState::Ready))?;
    let entry = self.cache.get_mut(&binding.source)?;
    self.clock = self.clock.wrapping_add(1);
    entry.used_at = self.clock;
    Some((entry.key, Arc::clone(&entry.data)))
  }

  pub fn retry(&mut self, id: &str) -> bool {
    let Some(binding) = self.bindings.get_mut(id) else {
      return false;
    };
    if !matches!(binding.state, LoadState::Failed(_)) {
      return false;
    }
    binding.state = LoadState::Queued;
    true
  }

  pub fn has_loading_models(&self) -> bool {
    self
      .bindings
      .values()
      .any(|binding| matches!(binding.state, LoadState::Pending(_) | LoadState::Queued))
  }

  pub fn needs_poll(&self) -> bool {
    self.maybe_active.is_some() || self.has_loading_models()
  }

  pub fn poll(&mut self, maybe_selected: Option<&str>) -> bool {
    let mut changed = false;
    if let Some(worker) = self.maybe_worker.as_ref() {
      match worker.replies.try_recv() {
        Ok(reply) => {
          self.maybe_active = None;
          changed |= self.accept(reply);
        },
        Err(TryRecvError::Disconnected) => {
          self.maybe_worker = None;
          if let Some(request) = self.maybe_active.take() {
            changed |= self.accept(Reply {
              request,
              result: Err("The asset loader stopped. Retry the model.".into()),
            });
          }
        },
        Err(TryRecvError::Empty) => {},
      }
    }
    if self.maybe_active.is_none()
      && let Some(request) = self.next_request(maybe_selected)
    {
      let sent = self.send(request.clone());
      match sent {
        Ok(()) => self.maybe_active = Some(request),
        Err(error) => {
          self.maybe_worker = None;
          changed |= self.accept(Reply {
            request,
            result: Err(error),
          });
        },
      }
    }
    changed
  }

  fn with_source(library: Arc<dyn LibraryModelSource>, limit: usize) -> Self {
    Self {
      bindings: HashMap::new(),
      cache: HashMap::new(),
      cache_bytes: 0,
      limit,
      scene: 0,
      sequence: 0,
      clock: 0,
      library,
      maybe_worker: None,
      maybe_active: None,
    }
  }

  fn next_request(&mut self, maybe_selected: Option<&str>) -> Option<Request> {
    let queued = |id: &str| {
      self
        .bindings
        .get(id)
        .is_some_and(|entry| matches!(entry.state, LoadState::Queued))
    };
    let id = maybe_selected.filter(|id| queued(id)).or_else(|| {
      self
        .bindings
        .iter()
        .filter(|(_, entry)| matches!(entry.state, LoadState::Queued))
        .map(|(id, _)| id.as_str())
        .min()
    })?;
    let id = id.to_owned();
    let binding = self.bindings.get_mut(&id)?;
    self.sequence = self.sequence.wrapping_add(1);
    binding.state = LoadState::Pending(self.sequence);
    Some(Request {
      scene: self.scene,
      number: self.sequence,
      node: id,
      source: binding.source.clone(),
    })
  }

  fn send(&mut self, request: Request) -> Result<(), String> {
    if self.maybe_worker.is_none() {
      self.maybe_worker = Some(Worker::start(Arc::clone(&self.library))?);
    }
    let worker = self
      .maybe_worker
      .as_ref()
      .ok_or_else(|| "The asset loader is unavailable.".to_owned())?;
    worker
      .jobs
      .try_send(request)
      .map_err(|error| format!("Could not queue the asset. {error}"))
  }

  fn accept(&mut self, reply: Reply) -> bool {
    let Request {
      scene,
      number,
      node,
      source,
    } = reply.request;
    let is_current = scene == self.scene
      && self.bindings.get(&node).is_some_and(|binding| {
        binding.source == source && matches!(binding.state, LoadState::Pending(ticket) if ticket == number)
      });
    if !is_current {
      return false;
    }
    let result = reply.result.and_then(|data| self.insert(source.clone(), number, data));
    for binding in self.bindings.values_mut().filter(|binding| binding.source == source) {
      binding.state = match &result {
        Ok(()) => LoadState::Ready,
        Err(error) => LoadState::Failed(error.clone()),
      };
    }
    true
  }

  fn insert(&mut self, source: Source, key: u64, asset: DecodedAsset) -> Result<(), String> {
    let bytes = asset.byte_size();
    if bytes > self.limit {
      return Err("The decoded model exceeds the Stage asset cache budget.".into());
    }
    self.evict(&source);
    while self.cache_bytes + bytes > self.limit {
      let Some(oldest) = self
        .cache
        .iter()
        .min_by_key(|(_, entry)| entry.used_at)
        .map(|(key, _)| key.clone())
      else {
        return Err("Could not allocate space in the Stage asset cache.".into());
      };
      self.evict(&oldest);
    }
    self.clock = self.clock.wrapping_add(1);
    self.cache.insert(
      source,
      Cached {
        key,
        data: Arc::new(asset),
        bytes,
        used_at: self.clock,
      },
    );
    self.cache_bytes += bytes;
    log::debug!("Stage decoded cache bytes={}", self.cache_bytes);
    Ok(())
  }

  fn evict(&mut self, source: &Source) {
    if let Some(entry) = self.cache.remove(source) {
      self.cache_bytes -= entry.bytes;
      for binding in self.bindings.values_mut().filter(|binding| &binding.source == source) {
        binding.state = LoadState::Failed(EVICTED.into());
      }
    }
  }
}

impl Source {
  fn for_kind(kind: &NodeKind, directory: &Path) -> Option<Self> {
    let NodeKind::Asset { reference } = kind else {
      return None;
    };
    Some(match reference {
      AssetReference::LocalPath(path) => Self::Local(directory.join(path)),
      AssetReference::MediaToken(token) => Self::Library(token.clone()),
    })
  }

  fn load(&self, library: &dyn LibraryModelSource) -> Result<DecodedAsset, String> {
    let start = Instant::now();
    let result = match self {
      Source::Local(path) => load_local(path).and_then(|bytes| decode_glb(&bytes).map_err(|error| error.to_string())),
      Source::Library(token) => {
        let max_bytes = NonZeroUsize::new(MAX_GLB_BYTES).ok_or_else(|| "The GLB limit is invalid.".to_owned())?;
        let bytes = library.load_glb(token, max_bytes)?;
        decode_glb(&bytes).map_err(|error| error.to_string())
      },
    };
    if let Ok(asset) = &result {
      log::info!(
        "Stage model decoded triangles={} decoded_bytes={} load_ms={:.2}",
        asset.triangle_count,
        asset.byte_size(),
        start.elapsed().as_secs_f64() * 1000.0,
      );
    }
    result
  }
}

impl Worker {
  fn start(library: Arc<dyn LibraryModelSource>) -> Result<Self, String> {
    let (jobs, next) = sync_channel::<Request>(1);
    let (send, replies) = sync_channel(1);
    thread::Builder::new()
      .name("artcraft-stage-assets".into())
      .spawn(move || {
        while let Ok(request) = next.recv() {
          let result = request.source.load(library.as_ref());
          if send.send(Reply { request, result }).is_err() {
            break;
          }
        }
      })
      .map_err(|error| format!("Could not start the asset loader. {error}"))?;
    Ok(Self { jobs, replies })
  }
}

impl LibraryModelSource for UnavailableLibrary {
  fn load_glb(&self, _token: &str, _max_bytes: NonZeroUsize) -> Result<Arc<[u8]>, String> {
    Err(LIBRARY_UNAVAILABLE.into())
  }
}

fn load_local(path: &Path) -> Result<Vec<u8>, String> {
  if !path
    .extension()
    .and_then(OsStr::to_str)
    .is_some_and(|extension| extension.eq_ignore_ascii_case("glb"))
  {
    return Err("Unsupported model format. Use a binary glTF (.glb) file.".into());
  }
  let access_error = |error: std::io::Error| {
    if error.kind() == std::io::ErrorKind::NotFound {
      "GLB file not found. Restore the file and retry.".to_owned()
    } else {
      format!("Could not read the GLB file. {error}")
    }
  };
  let metadata = fs::metadata(path).map_err(access_error)?;
  if !metadata.is_file() {
    return Err("A GLB asset must refer to a regular file.".into());
  }
  let too_large = || format!("GLB file exceeds the {} MiB limit.", MAX_GLB_BYTES / 1024 / 1024);
  if metadata.len() > MAX_GLB_BYTES as u64 {
    return Err(too_large());
  }
  let mut bytes = Vec::new();
  File::open(path)
    .map_err(access_error)?
    .take((MAX_GLB_BYTES + 1) as u64)
    .read_to_end(&mut bytes)
    .map_err(access_error)?;
  if bytes.len() > MAX_GLB_BYTES {
    return Err(too_large());
  }
  Ok(bytes)
}

#[cfg(test)]
mod tests;
