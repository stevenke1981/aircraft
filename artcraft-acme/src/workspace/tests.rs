use super::*;

use artcraft_core::backend::canvas::CanvasKind;
use artcraft_core::backend::tools::ToolSubmission;
use artcraft_core::backend::wire::{Job, Prompt};
use artcraft_core::models::{DEFAULT_IMAGE_MODEL, ModelInfo};
use serde_json::json;

use crate::view_model::Picker;

#[test]
fn observes_an_imported_session_and_lists_media_only_after_sign_in() {
  let now = Instant::now();
  let mut workspace = live(Account::Checking);
  workspace.frame(Page::Library, now);
  assert!(workspace.requests.is_empty());
  workspace.apply_event(Event::Session(Some(user())), now);
  workspace.apply_event(Event::Credits(71), now);
  workspace.frame(Page::Library, now);
  assert!(matches!(&workspace.account, Account::SignedIn(user) if user.username == "sample-artist"));
  assert_eq!(workspace.maybe_credits, Some(71));
  assert!(workspace.requests.iter().any(|request| matches!(request, Request::Jobs)));
  assert!(
    matches!(workspace.requests.last(), Some(Request::Page(GalleryId::Library, _, user, 0)) if user == "sample-artist")
  );
}

#[test]
fn sign_in_carries_device_approval_and_recovers_from_a_rejected_attempt() {
  let mut workspace = live(Account::SignedOut);
  let now = Instant::now();
  workspace.sign_in_password("".into(), "fixture".into());
  assert!(workspace.requests.is_empty());
  workspace.sign_in_browser();
  workspace.sign_in_browser();
  assert!(matches!(workspace.requests.as_slice(), [Request::Browser]));
  workspace.apply_event(Event::DeviceLogin { url: "https://example.test/approve".into(), code: "AB-CD".into() }, now);
  assert!(matches!(&workspace.login, LoginStatus::Browser(Some(approval)) if approval.code == "AB-CD"));
  workspace.apply_event(Event::LoginFailed("Denied".into()), now);
  workspace.sign_in_password(" sample-artist ".into(), "fixture".into());
  assert!(
    matches!(workspace.requests.last(), Some(Request::Password(user, secret)) if user == "sample-artist" && secret == "fixture")
  );
  workspace.apply_event(Event::Session(Some(user())), now);
  assert!(matches!(workspace.account, Account::SignedIn(_)));
  assert!(matches!(workspace.login, LoginStatus::Idle));
}

#[test]
fn current_options_determine_the_quote_and_the_enqueued_request() {
  let now = Instant::now();
  let mut workspace = live(Account::SignedIn(user()));
  let model = image_model();
  workspace.apply_event(Event::Models(Modality::Image, Ok(vec![model.clone()])), now);
  workspace.model_mut().set_prompt(Media::Image, "  Boats in the harbor  ".into());
  workspace.request_price(Media::Image);
  let (old, initial_fields) = last_estimate(&workspace);
  assert_eq!(initial_fields.get("aspect_ratio"), Some(&json!("auto")));
  let requested_count = model.batch_sizes[1].to_string();
  workspace.model_mut().select(Media::Image, Picker::Count, &requested_count);
  workspace.request_price(Media::Image);
  let (current, fields) = last_estimate(&workspace);
  assert_ne!(old, current);
  assert_ne!(initial_fields, fields);
  workspace.apply_event(Event::Cost { key: old, credits: Some(5) }, now);
  assert_eq!(workspace.price(Media::Image), Some(Price::Loading));
  workspace.apply_event(Event::Cost { key: current, credits: Some(15) }, now);
  assert_eq!(workspace.price(Media::Image), Some(Price::Credits(15)));
  workspace.generate(Media::Image);
  workspace.generate(Media::Image);
  let requests = workspace
    .requests
    .iter()
    .filter_map(|request| match request {
      Request::Generate(Media::Image, request) => Some(request),
      _ => None,
    })
    .collect::<Vec<_>>();
  assert_eq!(requests.len(), 1);
  let request = requests[0];
  let mut sent = request.fields.clone();
  assert_eq!(sent.remove("prompt"), Some(json!("Boats in the harbor")));
  assert_eq!(sent, fields);
  assert_eq!(request.meta.batch_count, u32::from(model.batch_sizes[1]));
}

#[test]
fn enqueued_jobs_transition_to_a_media_card_or_a_dismissible_failure() {
  let now = Instant::now();
  let mut workspace = live(Account::SignedIn(user()));
  let image = GalleryId::Create(Media::Image);
  let model = image_model();
  workspace.apply_event(Event::Models(Modality::Image, Ok(vec![model.clone()])), now);
  workspace.model_mut().set_prompt(Media::Image, "Mountain lake".into());
  workspace.generate(Media::Image);
  let Some(Request::Generate(_, request)) = workspace.requests.pop() else {
    panic!("generate did not submit");
  };
  workspace.apply_event(
    Event::Enqueued {
      modality: Modality::Image,
      job_tokens: vec!["success".into(), "fail".into()],
      meta: request.meta,
    },
    now,
  );
  assert_eq!(workspace.gallery(image).store.pending.len(), 2);
  assert_eq!(workspace.gallery(image).store.pending[0].prompt, "Mountain lake");
  let mut completed = job("success", "complete_success");
  completed.maybe_result = Some(
    serde_json::from_value(json!({
      "entity_token": "image-result", "media_links": { "cdn_url": "https://example.test/lake.png" }
    }))
    .unwrap(),
  );
  let failed = job("fail", "complete_failure");
  workspace.apply_event(Event::Jobs(vec![completed.clone(), failed.clone()]), now);
  assert!(workspace.gallery(image).store.pending.is_empty());
  assert!(workspace.item(image, "image-result").unwrap().thumbnail.is_some());
  assert_eq!(workspace.gallery(image).store.failed[0].job_token, "fail");
  workspace.gallery_mut(image).store.dismiss("fail");
  workspace.apply_event(Event::Jobs(vec![completed, failed]), now);
  assert!(workspace.gallery(image).store.failed.is_empty());
  assert_eq!(workspace.gallery(image).store.items.len(), 1);
}

#[test]
fn canvas_jobs_resolve_through_the_shared_job_poll_and_library() {
  let now = Instant::now();
  let mut workspace = live(Account::SignedIn(user()));
  let request = || CanvasRequest { image_png: vec![1], prompt: "Restore a cloud".into(), kind: CanvasKind::Prompted };
  workspace.submit_canvas(request(), now);
  workspace.submit_canvas(request(), now);
  let [Request::Tool(server_tools::Request::Canvas(id, input))] = workspace.requests.as_slice() else {
    panic!("the canvas should have one active submission")
  };
  assert_eq!(input.prompt, "Restore a cloud");
  let id = *id;

  let mut completed = job("canvas-job", "complete_success");
  completed.maybe_result = Some(
    serde_json::from_value(json!({
      "entity_token": "canvas-result", "media_links": {"cdn_url": "https://example.test/canvas.png"}
    }))
    .unwrap(),
  );
  workspace.apply_event(Event::Jobs(vec![completed]), now);
  workspace.apply_tool_event(
    ToolEvent::Submitted { id, result: Ok(ToolSubmission::Session(vec!["canvas-job".into()])) },
    now,
  );
  assert!(matches!(workspace.requests.last(), Some(Request::Tool(server_tools::Request::Asset(key, token)))
    if *key == id && token == "canvas-result"));
  workspace.apply_tool_event(ToolEvent::Asset { id, result: Err("No extra metadata".into()) }, now);

  assert!(workspace.can_submit_canvas());
  assert!(workspace.item(GalleryId::Library, "canvas-result").is_some());
  assert!(workspace.canvas_cloud().job.unwrap().can_open);
}

#[test]
fn first_poll_preserves_a_fast_completion_that_precedes_the_enqueue_reply() {
  let now = Instant::now();
  let mut workspace = live(Account::SignedIn(user()));
  let image = GalleryId::Create(Media::Image);
  workspace.apply_event(Event::Models(Modality::Image, Ok(vec![image_model()])), now);
  workspace.model_mut().set_prompt(Media::Image, "A lake".into());
  workspace.generate(Media::Image);
  let Some(Request::Generate(_, request)) = workspace.requests.pop() else {
    panic!("generate did not submit");
  };
  let result = |token: &str| {
    let mut complete = job(token, "complete_success");
    complete.maybe_result = Some(
      serde_json::from_value(json!({
        "entity_token": token, "media_links": { "cdn_url": "https://example.test/lake.png" }
      }))
      .unwrap(),
    );
    complete
  };
  workspace.apply_event(Event::Jobs(vec![result("older"), result("fast"), job("failed", "complete_failure")]), now);
  workspace.apply_event(
    Event::Enqueued { modality: Modality::Image, job_tokens: vec!["fast".into()], meta: request.meta },
    now,
  );
  assert!(workspace.item(image, "fast").is_some());
  assert!(workspace.item(image, "older").is_none());
  assert!(workspace.gallery(image).store.pending.is_empty());
  assert!(workspace.gallery(image).store.failed.iter().any(|item| item.job_token == "failed"));
}

#[test]
fn library_retry_and_paging_keep_results_for_the_matching_request() {
  let now = Instant::now();
  let library = GalleryId::Library;
  let mut workspace = live(Account::SignedIn(user()));
  workspace.load_more(library, None);
  let (first, initial_page) = last_page(&workspace, library);
  workspace.apply_event(Event::LibraryFailed { key: first.clone(), message: "Service unavailable".into() }, now);
  assert!(!workspace.gallery(library).store.loading);
  assert!(workspace.gallery(library).store.has_more);
  workspace.load_more(library, None);
  let (replacement, retried) = last_page(&workspace, library);
  assert_eq!(retried, initial_page);
  let image = fixture_media("image", "image");
  let video = fixture_media("video", "video");
  workspace
    .apply_event(Event::LibraryPage { key: first, page: retried, items: vec![video.clone()], total_pages: 2 }, now);
  assert!(workspace.gallery(library).store.items.is_empty());
  workspace
    .apply_event(Event::LibraryPage { key: replacement, page: retried, items: vec![image], total_pages: 2 }, now);
  workspace.load_more(library, Some(workspace.gallery(library).total()));
  let (next, next_page) = last_page(&workspace, library);
  assert!(next_page > retried);
  workspace.apply_event(Event::LibraryPage { key: next, page: next_page, items: vec![video], total_pages: 2 }, now);
  assert!(workspace.gallery(library).offset > 0);
  assert_eq!(workspace.item(library, "video").unwrap().kind, MediaKind::Video);
  assert!(!workspace.gallery(library).store.has_more);
}

#[test]
fn prompt_download_and_delete_use_the_selected_file_and_delete_waits_for_confirmation() {
  let now = Instant::now();
  let library = GalleryId::Library;
  let mut workspace = live(Account::SignedIn(user()));
  let kept = fixture_media("kept", "image");
  let removed = fixture_media("removed", "image");
  workspace.gallery_mut(library).store.apply_batch(MediaKind::Image, &[kept.clone(), removed.clone()]);
  workspace.request_prompt(library, "removed", now);
  assert!(matches!(workspace.requests.last(), Some(Request::Prompt(token)) if token == "prompt-removed"));
  workspace.apply_event(
    Event::Prompt(Prompt {
      token: "prompt-removed".into(),
      maybe_positive_prompt: Some("A quiet field".into()),
      ..Prompt::default()
    }),
    now,
  );
  let item = workspace.item(library, "removed").unwrap();
  assert_eq!(workspace.prompt(item), Some("A quiet field"));
  let destination = PathBuf::from("chosen-image.png");
  workspace.download(library, "removed", destination.clone());
  assert!(
    matches!(workspace.requests.last(), Some(Request::Download(url, path)) if url.ends_with("/removed.png") && path == &destination)
  );
  workspace.apply_event(Event::Saved(destination), now);

  workspace.load_more(library, None);
  let (key, page) = last_page(&workspace, library);
  workspace.delete(library, "removed".into(), now);
  assert!(matches!(workspace.requests.last(), Some(Request::Delete(token)) if token == "removed"));
  assert!(workspace.item(library, "removed").is_some());
  workspace.apply_event(Event::Deleted("removed".into()), now);
  workspace.apply_event(Event::LibraryPage { key, page, items: vec![removed, kept], total_pages: 1 }, now);
  assert!(workspace.item(library, "removed").is_none());
  assert!(workspace.item(library, "kept").is_some());
}

fn live(account: Account) -> Workspace {
  Workspace::new(Models::Live(Box::default()), None, account)
}

fn user() -> SessionUser {
  SessionUser { username: "sample-artist".into(), display_name: "Sample artist".into(), ..SessionUser::default() }
}

fn image_model() -> ModelInfo {
  ModelInfo {
    id: DEFAULT_IMAGE_MODEL.into(),
    name: "Image model".into(),
    prompt_supported: true,
    aspect_default: Some("auto".into()),
    batch_sizes: vec![1, 2],
    batch_default: 1,
    ..ModelInfo::default()
  }
}

fn job(token: &str, status: &str) -> Job {
  let timestamp = chrono::Utc::now().to_rfc3339();
  serde_json::from_value(json!({
    "job_token": token, "request": { "inference_category": "omni_gen_image" },
    "status": { "status": status }, "created_at": timestamp, "updated_at": timestamp
  }))
  .unwrap()
}

fn fixture_media(token: &str, kind: &str) -> MediaFile {
  serde_json::from_value(json!({
    "token": token, "media_class": kind, "maybe_prompt_token": format!("prompt-{token}"),
    "media_links": { "cdn_url": format!("https://example.test/{token}.png") }
  }))
  .unwrap()
}

fn last_estimate(workspace: &Workspace) -> (String, Map<String, Value>) {
  let Some(Request::Estimate(Media::Image, key, fields)) = workspace.requests.last() else {
    panic!("image estimate request missing");
  };
  (key.clone(), fields.clone())
}

fn last_page(workspace: &Workspace, gallery: GalleryId) -> (String, u32) {
  let Some(Request::Page(requested, key, _, page)) = workspace.requests.last() else {
    panic!("library request missing");
  };
  assert_eq!(*requested, gallery);
  (key.clone(), *page)
}
