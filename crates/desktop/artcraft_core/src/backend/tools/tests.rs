use super::*;

#[test]
fn angle_estimates_and_submissions_point_at_the_same_input_and_view() {
  let request = ToolRequest::Angles {
    image: "mf_source".into(),
    model: "flux_2_lora_angles".into(),
    yaw: 315,
    pitch: -30,
    zoom: 5,
  };
  let (estimate_kind, mut estimate) = request.omni_fields(true).unwrap();
  let (submit_kind, mut submission) = request.omni_fields(false).unwrap();
  assert_eq!(estimate_kind, submit_kind);
  assert_eq!(estimate.remove("image_batch_count"), Some(json!(1)));
  assert_eq!(submission.remove("prompt"), Some(json!("")));
  assert_eq!(estimate, submission);
  assert_eq!(submission["image_media_tokens"], json!(["mf_source"]));
  assert_eq!(submission["adjust_vertical_angle"], json!(-30));
}

#[test]
fn world_submission_keeps_ordered_references_and_the_optional_prompt() {
  let request = ToolRequest::Asset {
    kind: AssetKind::Splat,
    model: "marble_1p1".into(),
    images: vec!["mf_first".into(), "mf_second".into()],
    prompt: "  Orchard  ".into(),
  };
  let (kind, fields) = request.omni_fields(false).unwrap();
  assert_eq!(kind, "splat");
  assert_eq!(fields["reference_image_media_tokens"], json!(["mf_first", "mf_second"]));
  assert_eq!(fields["prompt"], "Orchard");
  assert!(!request.omni_fields(true).unwrap().1.contains_key("prompt"));
}

#[test]
fn the_3d_asset_uses_its_cover_and_never_shows_binary_as_a_thumbnail() {
  let payload = json!({"token":"mf_object", "media_class":"mesh", "media_type":"glb",
    "media_links":{"cdn_url":"https://example.test/file.glb"}});
  let file: ToolAsset = serde_json::from_value(payload.clone()).unwrap();
  assert_eq!(file.file.media_type, "glb");
  assert!(file.thumbnail().is_none());
  let mut payload = payload;
  payload["cover_image"] = json!({"maybe_links":{"cdn_url":"https://example.test/cover.png"}});
  let file: ToolAsset = serde_json::from_value(payload).unwrap();
  assert_eq!(file.thumbnail().as_deref(), Some("https://example.test/cover.png"));
}
