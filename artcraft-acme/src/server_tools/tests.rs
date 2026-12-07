use super::*;
use serde_json::json;

#[test]
fn replacing_a_reference_ignores_its_late_upload() {
  let mut state = ServerTools::new();
  let mut next = 0;
  let now = Instant::now();
  let old = choose_image(&mut state, Tool::Angles, "old.png", &mut next);
  let chosen = choose_image(&mut state, Tool::Angles, "new.png", &mut next);
  assert!(!state.uploaded(old, Ok(uploaded("mf_old"))));
  assert!(state.submit(Tool::Angles, now, &mut next).is_none());
  assert!(state.uploaded(chosen, Ok(uploaded("mf_selected"))));
  let Some(Request::Submit(_, ToolRequest::Angles { image, .. })) = state.submit(Tool::Angles, now, &mut next) else {
    panic!("Missing tool submission");
  };
  assert_eq!(image, "mf_selected");
}

#[test]
fn a_job_is_resolved_by_its_token_even_if_polling_returns_before_submission() {
  let mut state = ServerTools::new();
  let mut next = 0;
  let now = Instant::now();
  let tool = Tool::BackgroundRemoval;
  let id = choose_image(&mut state, tool, "image.png", &mut next);
  state.uploaded(id, Ok(uploaded("mf_source")));
  let Some(Request::Submit(id, _)) = state.submit(tool, now, &mut next) else {
    panic!("Missing tool submission");
  };
  let jobs: Vec<Job> = serde_json::from_value(json!([
    {"job_token":"other", "status":{"status":"complete_success"}, "maybe_result":{"entity_token":"mf_other"}},
    {"job_token":"matching", "status":{"status":"complete_success"}, "maybe_result":{"entity_token":"mf_done",
      "media_links":{"cdn_url":"https://example.test/file.png"}}}
  ]))
  .unwrap();
  assert!(state.poll_jobs(&jobs, now).is_empty());
  let (requests, _) = state.tool_event(
    ToolEvent::Submitted { id, result: Ok(ToolSubmission::Session(vec!["matching".into()])) },
    now,
    &mut next,
  );
  assert!(matches!(requests.as_slice(), [Request::Asset(key, token)] if *key == id && token == "mf_done"));
  let (_, completed) = state.tool_event(ToolEvent::Asset { id, result: Err("Unavailable".into()) }, now, &mut next);
  assert_eq!(completed.unwrap().file.token, "mf_done");
  assert!(state.output(tool, &id.to_string()).is_some());
  assert!(state.output(Tool::Angles, &id.to_string()).is_none());
}

#[test]
fn changing_angles_invalidates_the_quote_and_keeps_the_selected_image() {
  let mut state = ServerTools::new();
  let mut next = 0;
  let now = Instant::now();
  let tool = Tool::Angles;
  let id = choose_image(&mut state, tool, "image.png", &mut next);
  state.uploaded(id, Ok(uploaded("mf_reference")));
  let first = state.frame(Some(tool), true, now, &mut next);
  let [Request::Estimate(first, _)] = first.as_slice() else {
    panic!("Missing quote");
  };
  state.settings(tool, Setting::Yaw(90));
  let latest = state.frame(Some(tool), true, now, &mut next);
  let [Request::Estimate(latest, ToolRequest::Angles { image, yaw, .. })] = latest.as_slice() else {
    panic!("Missing updated quote");
  };
  assert_ne!(first, latest);
  assert_eq!(image, "mf_reference");
  assert_eq!(*yaw, 90);
  state.tool_event(ToolEvent::Cost { id: *first, result: Ok(Some(1)) }, now, &mut next);
  assert!(state.panel(tool, true, false).submit.contains("estimating"));
  state.tool_event(ToolEvent::Cost { id: *latest, result: Ok(Some(8)) }, now, &mut next);
  assert!(state.panel(tool, true, false).submit.contains("8 credits"));
}

fn choose_image(state: &mut ServerTools, tool: Tool, name: &str, next: &mut u64) -> u64 {
  let requests = state.choose_files(tool, false, vec![PathBuf::from(name)], false, next);
  let [Request::Upload(id, RefKind::Image, _)] = requests.as_slice() else {
    panic!("Missing image upload");
  };
  *id
}

fn uploaded(token: &str) -> UploadedMedia {
  UploadedMedia { token: token.into(), duration_secs: 0.0, thumbnail: None, full_url: None }
}
