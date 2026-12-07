use std::fs;
use std::sync::Mutex;
use std::time::Duration;

use artcraft_stage::{PrimitiveKind, SceneEditor, StageNode};
use serde_json::json;

use super::*;
use super::super::{Stage, StageAction};

struct FixtureLibrary {
  bytes: Arc<[u8]>,
}

impl LibraryModelSource for FixtureLibrary {
  fn load_glb(&self, token: &str, max_bytes: NonZeroUsize) -> Result<Arc<[u8]>, String> {
    assert_eq!(token, "model-fixture");
    assert!(self.bytes.len() <= max_bytes.get());
    Ok(Arc::clone(&self.bytes))
  }
}

#[test]
fn late_library_reply_cannot_attach_to_a_replaced_scene_with_the_same_node_id() {
  let library = library();
  let mut assets = Assets::with_source(library.clone(), CACHE_BYTES);
  let scene = document(AssetReference::MediaToken("model-fixture".into()));
  assets.sync(&scene, Path::new("."));
  let reply = finish_next(&mut assets, library.as_ref());

  assets.replace_scene(&scene, Path::new("."));
  let current = assets.next_request(None).unwrap();
  assert!(!assets.accept(reply));
  assert!(assets.cache.is_empty());
  assert!(matches!(assets.status("asset"), Some(Status::Loading)));
  let result = current.source.load(library.as_ref());
  assert!(assets.accept(Reply {
    request: current,
    result
  }));
  assert!(assets.model("asset").is_some());
}

#[test]
fn deleting_and_restoring_a_node_invalidates_its_pending_asset_request() {
  let library = library();
  let mut assets = Assets::with_source(library.clone(), CACHE_BYTES);
  let scene = document(AssetReference::MediaToken("model-fixture".into()));
  assets.sync(&scene, Path::new("."));
  let reply = finish_next(&mut assets, library.as_ref());

  assets.sync(&StageDocument::new(), Path::new("."));
  assert!(!assets.accept(Reply {
    request: reply.request.clone(),
    result: reply.request.source.load(library.as_ref())
  }));
  assets.sync(&scene, Path::new("."));
  let current = assets.next_request(None).unwrap();
  assert!(!assets.accept(reply));
  assert!(assets.cache.is_empty());
  let result = current.source.load(library.as_ref());
  assert!(assets.accept(Reply {
    request: current,
    result
  }));
  assert!(assets.model("asset").is_some());
}

#[test]
fn local_and_library_models_share_the_decoded_budget_and_retry_recovers_a_missing_file() {
  let folder = tempfile::tempdir().unwrap();
  let library = library();
  let budget = decode_glb(&library.bytes).unwrap().byte_size();
  let mut assets = Assets::with_source(library.clone(), budget);
  let mut local = StageNode::new(
    "local",
    "Local",
    NodeKind::Asset {
      reference: AssetReference::LocalPath("model.glb".into()),
    },
  );
  local.transform.position[0] = 3.0;
  let remote = document(AssetReference::MediaToken("model-fixture".into())).nodes()[0].clone();
  let scene = StageDocument::from_parts(vec![local, remote], vec![], None).unwrap();
  assets.sync(&scene, folder.path());
  for _ in 0..2 {
    let reply = finish_next(&mut assets, library.as_ref());
    assert!(assets.accept(reply));
  }
  assert!(matches!(assets.status("local"), Some(Status::Failed(reason)) if reason.contains("not found")));
  assert!(assets.model("asset").is_some());

  fs::write(folder.path().join("model.glb"), &library.bytes).unwrap();
  assert!(assets.retry("local"));
  let reply = finish_next(&mut assets, library.as_ref());
  assert!(assets.accept(reply));
  assert!(assets.model("local").is_some());
  assert!(matches!(assets.status("asset"), Some(Status::Failed(reason)) if reason.contains("evicted")));
  assert_eq!(assets.cache_bytes, budget);
  assert_eq!(scene.node("local").unwrap().transform.position[0], 3.0);
}

#[test]
fn importing_a_cached_model_does_not_leave_a_loading_notice() {
  let folder = tempfile::tempdir().unwrap();
  let path = folder.path().join("model.glb");
  let fixture = library();
  fs::write(&path, &fixture.bytes).unwrap();
  let mut stage = Stage::new().unwrap();
  assert!(stage.import_glb(path.clone(), None));
  assert!(stage.maybe_notice.as_deref().is_some_and(|notice| notice.starts_with("Loading ")));
  let reply = finish_next(&mut stage.assets, fixture.as_ref());
  assert!(stage.assets.accept(reply));
  let (key, _) = stage.assets.model(&stage.selected_node().unwrap().id).unwrap();

  assert!(stage.import_glb(path, None));
  assert_eq!(stage.assets.model(&stage.selected_node().unwrap().id).unwrap().0, key);
  assert!(!stage.assets.has_loading_models());
  assert!(stage.maybe_notice.as_deref().is_some_and(|notice| !notice.starts_with("Loading ")));
}

#[test]
fn stage_handles_commands_while_an_asset_job_is_waiting_for_bytes() {
  let (started, requested) = sync_channel(1);
  let (release, held) = sync_channel(1);
  let mut stage = Stage::new().unwrap();
  stage.assets = Assets::with_source(
    Arc::new(HeldLibrary {
      started,
      held: Mutex::new(held),
    }),
    CACHE_BYTES,
  );
  let document = document(AssetReference::MediaToken("model-fixture".into()));
  stage.assets.sync(&document, Path::new("."));
  stage.editor = SceneEditor::new(document);
  stage.poll();
  requested.recv_timeout(Duration::from_secs(3)).unwrap();

  stage.activate(StageAction::Add(PrimitiveKind::Sphere));
  assert_eq!(stage.editor.document().nodes().len(), 2);
  assert!(stage.editor.can_undo());
  assert!(matches!(stage.assets.status("asset"), Some(Status::Loading)));
  release.send(()).unwrap();
}

struct HeldLibrary {
  started: SyncSender<()>,
  held: Mutex<Receiver<()>>,
}

impl LibraryModelSource for HeldLibrary {
  fn load_glb(&self, _token: &str, _max_bytes: NonZeroUsize) -> Result<Arc<[u8]>, String> {
    self.started.send(()).map_err(|error| error.to_string())?;
    self
      .held
      .lock()
      .map_err(|error| error.to_string())?
      .recv_timeout(Duration::from_secs(3))
      .map_err(|error| error.to_string())?;
    Ok(library().bytes.clone())
  }
}

fn finish_next(assets: &mut Assets, library: &dyn LibraryModelSource) -> Reply {
  let request = assets.next_request(None).unwrap();
  let result = request.source.load(library);
  Reply { request, result }
}

fn document(reference: AssetReference) -> StageDocument {
  StageDocument::from_parts(
    vec![StageNode::new(
      "asset",
      "Procedural triangle",
      NodeKind::Asset { reference },
    )],
    vec![],
    None,
  )
  .unwrap()
}

fn library() -> Arc<FixtureLibrary> {
  // Original, in-memory glTF 2.0 test triangle. Its positions are expressed in metres.
  let mut json = serde_json::to_vec(&json!({
    "asset": {"version": "2.0"},
    "scene": 0,
    "scenes": [{"nodes":[0]}],
    "nodes": [{"mesh":0}],
    "meshes": [{"primitives":[{"attributes":{"POSITION":0}}]}],
    "buffers": [{"byteLength":36}],
    "bufferViews": [{"buffer":0,"byteLength":36}],
    "accessors": [{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,1,0]}],
  }))
  .unwrap();
  json.resize(json.len().next_multiple_of(4), b' ');
  let mut bytes = b"glTF".to_vec();
  bytes.extend_from_slice(&2_u32.to_le_bytes());
  bytes.extend_from_slice(&(12 + 8 + json.len() as u32 + 8 + 36).to_le_bytes());
  bytes.extend_from_slice(&(json.len() as u32).to_le_bytes());
  bytes.extend_from_slice(b"JSON");
  bytes.extend_from_slice(&json);
  bytes.extend_from_slice(&36_u32.to_le_bytes());
  bytes.extend_from_slice(b"BIN\0");
  for position in [0.0_f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
    bytes.extend_from_slice(&position.to_le_bytes());
  }
  Arc::new(FixtureLibrary { bytes: bytes.into() })
}
