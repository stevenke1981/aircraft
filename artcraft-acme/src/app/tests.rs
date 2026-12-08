use super::*;

use accesskit::{Node, Role, TextSelection, Toggled};
use artcraft_core::backend::wire::SessionUser;
use artcraft_core::backend::{Event, Modality};
use artcraft_core::models::{DEFAULT_IMAGE_MODEL, ModelInfo};
use artcraft_stage::viewport::Axis;

use crate::stage::{CameraField, Field, FieldGroup};
use crate::view_model::Media;

#[test]
fn stage_asset_retry_keeps_keyboard_focus_in_the_outliner() {
  use artcraft_stage::{AssetReference, NodeKind, StageDocument, StageNode, project};

  let folder = tempfile::tempdir().unwrap();
  let path = folder.path().join("missing.stage.json");
  let node = StageNode::new(
    "missing",
    "Missing geometry",
    NodeKind::Asset {
      reference: AssetReference::LocalPath("missing.glb".into()),
    },
  );
  let document = StageDocument::from_parts(vec![node], vec![], None).unwrap();
  project::save(&path, &document, Some(folder.path())).unwrap();
  let retry = Action::Stage(StageAction::RetryAsset("missing".into()));
  let mut app = App::new(Workspace::mock(), Page::Stage).unwrap();
  app.open_stage_project(path);
  let start = Instant::now();
  let frame = loop {
    let frame = minimum_frame(&mut app);
    if app.controls.id(&retry).is_some() {
      break frame;
    }
    assert!(
      start.elapsed() < std::time::Duration::from_secs(4),
      "Missing asset did not expose Retry"
    );
    std::thread::sleep(std::time::Duration::from_millis(4));
  };
  assert!(find_node(&frame, Role::Button, "Retry").supports_action(AccessAction::Click));
  assert!(find_node(&frame, Role::Group, "Inspector").bounds().unwrap().y1 <= f64::from(t::WINDOW_MIN_HEIGHT));
  app.focus_action(&retry).unwrap();
  app.key(Key::Named(NamedKey::Enter), None, ModifiersState::empty(), false);
  let frame = minimum_frame(&mut app);
  let row = app
    .controls
    .id(&Action::Stage(StageAction::Select("missing".into())))
    .unwrap();
  assert_eq!(frame.access.focus, to_access_id(row));
}

#[test]
fn render_camera_fields_and_cancelled_capture_retry_are_accessible() {
  let mut app = App::new(Workspace::mock(), Page::Stage).unwrap();
  minimum_frame(&mut app);
  let settings = Action::Stage(StageAction::CameraSettings);
  app.focus_action(&settings).unwrap();
  app.key(Key::Named(NamedKey::Enter), None, ModifiersState::empty(), false);
  app.dispatch(Action::Stage(StageAction::ToggleCameraView));
  let frame = minimum_frame(&mut app);
  assert!(find_node(&frame, Role::Canvas, crate::stage::CAMERA_PREVIEW_LABEL)
    .description()
    .is_some_and(|description| description.contains("Toggle View through camera")));
  let width = Action::Stage(StageAction::Edit(NumberField::Camera(CameraField::Width)));
  let width_id = to_access_id(app.controls.id(&width).unwrap());
  assert!(find_node(&frame, Role::TextInput, "Output width (pixels)").supports_action(AccessAction::SetValue));
  assert!(find_node(&frame, Role::TextInput, "Camera rotation Z (degrees)").supports_action(AccessAction::Focus));
  assert!(find_node(&frame, Role::TextInput, "Output height (pixels)").bounds().unwrap().y1
    <= f64::from(t::WINDOW_MIN_HEIGHT - t::SM));

  let initial = app.stage.field_value(NumberField::Camera(CameraField::Width)).unwrap();
  app.access_action(ActionRequest { action: AccessAction::Focus, target: width_id, data: None });
  app.ime_commit("4097");
  app.key(Key::Named(NamedKey::Enter), None, ModifiersState::empty(), false);
  assert_eq!(app.stage.field_value(NumberField::Camera(CameraField::Width)).unwrap(), initial);
  let frame = minimum_frame(&mut app);
  assert!(frame.access.nodes.iter().any(|(_, node)| node.label().is_some_and(|label| label.contains("4096"))));

  app.key(Key::Named(NamedKey::Escape), None, ModifiersState::empty(), false);
  app.access_action(ActionRequest { action: AccessAction::Focus, target: width_id, data: None });
  app.ime_commit("731");
  app.key(Key::Named(NamedKey::Enter), None, ModifiersState::empty(), false);
  minimum_frame(&mut app);
  assert_ne!(app.stage.field_value(NumberField::Camera(CameraField::Width)).unwrap(), initial);

  let save = Action::Stage(StageAction::CapturePng);
  app.focus_action(&save).unwrap();
  assert_eq!(
    app.key(Key::Named(NamedKey::Enter), None, ModifiersState::empty(), false),
    Some(Effect::StageDialog(StageDialog::CapturePng))
  );
  app.stage_dialog_cancelled(StageDialog::CapturePng);
  let frame = minimum_frame(&mut app);
  let retry = app.controls.id(&Action::Stage(StageAction::RetryCapture)).unwrap();
  assert_eq!(frame.access.focus, to_access_id(retry));
  assert!(frame.access.nodes.iter().any(|(_, node)| node.label().is_some_and(|label| label.contains("PNG save cancelled"))));
  assert_eq!(
    app.key(Key::Named(NamedKey::Enter), None, ModifiersState::empty(), false),
    Some(Effect::StageDialog(StageDialog::CapturePng))
  );
}

#[test]
fn stage_keyboard_edits_outliner_and_history_at_minimum_size() {
  let mut app = App::new(Workspace::mock(), Page::Stage).unwrap();
  let mut frame = app.frame(t::WINDOW_MIN_WIDTH, t::WINDOW_MIN_HEIGHT, 1.5).unwrap();
  let surface = &Action::Stage(StageAction::Viewport);
  let field = Action::Stage(StageAction::Edit(NumberField::Object(Field {
    group: FieldGroup::Position,
    axis: Axis::X,
  })));
  let shortcut = if cfg!(target_os = "macos") {
    ModifiersState::SUPER
  } else {
    ModifiersState::CONTROL
  };
  assert_eq!(frame.access.focus, to_access_id(app.controls.id(surface).unwrap()));
  assert!(find_node(&frame, Role::Canvas, "3D viewport").supports_action(AccessAction::Focus));
  assert!(find_node(&frame, Role::ListBox, "Scene objects").bounds().is_some());
  let inspector = find_node(&frame, Role::Group, "Inspector").bounds().unwrap();
  assert!(inspector.y1 <= f64::from(t::WINDOW_MIN_HEIGHT - t::SM));
  for control in &app.controls.buttons {
    let rect = control.rect;
    assert!(
      rect.origin.x.get() >= 0.0 && rect.origin.x.get() + rect.size.width.get() <= t::WINDOW_MIN_WIDTH + t::LINE_W,
      "{:?} {rect:?}",
      control.action
    );
    assert!(
      rect.origin.y.get() >= 0.0 && rect.origin.y.get() + rect.size.height.get() <= t::WINDOW_MIN_HEIGHT + t::LINE_W,
      "{:?} {rect:?}",
      control.action
    );
  }

  let box_row = app
    .controls
    .id(&Action::Stage(StageAction::Select("box".into())))
    .unwrap();
  app.access_action(ActionRequest {
    action: AccessAction::Focus,
    target: to_access_id(box_row),
    data: None,
  });
  app.key(Key::Named(NamedKey::ArrowDown), None, ModifiersState::empty(), false);
  frame = minimum_frame(&mut app);
  let sphere_row = app
    .controls
    .id(&Action::Stage(StageAction::Select("sphere".into())))
    .unwrap();
  assert_eq!(frame.access.focus, to_access_id(sphere_row));
  let sphere = frame
    .access
    .nodes
    .iter()
    .find(|(id, _)| *id == to_access_id(sphere_row))
    .unwrap();
  assert_eq!(sphere.1.is_selected(), Some(true));

  let initial = find_node(&frame, Role::TextInput, "Position X")
    .value()
    .unwrap()
    .to_owned();
  let field_access = to_access_id(app.controls.id(&field).unwrap());
  app.access_action(ActionRequest {
    action: AccessAction::Focus,
    target: field_access,
    data: None,
  });
  app.ime_commit("2.75");
  frame = minimum_frame(&mut app);
  assert_eq!(find_node(&frame, Role::TextInput, "Position X").value(), Some("2.75"));
  app.key(Key::Named(NamedKey::Enter), None, ModifiersState::empty(), false);

  app.dispatch(Action::Navigate(Page::Home));
  minimum_frame(&mut app);
  app.dispatch(Action::Navigate(Page::Stage));
  frame = minimum_frame(&mut app);
  assert_eq!(frame.access.focus, to_access_id(app.controls.id(surface).unwrap()));
  assert_eq!(find_node(&frame, Role::TextInput, "Position X").value(), Some("2.75"));
  app.key(Key::Character("z"), None, shortcut, false);
  frame = minimum_frame(&mut app);
  assert_eq!(
    find_node(&frame, Role::TextInput, "Position X").value(),
    Some(initial.as_str())
  );
  app.key(Key::Character("Z"), None, shortcut | ModifiersState::SHIFT, false);
  app.key(Key::Character("l"), None, ModifiersState::empty(), false);
  frame = minimum_frame(&mut app);
  let locked = find_node(&frame, Role::TextInput, "Position X");
  assert!(locked.is_disabled());
  assert!(!locked.supports_action(AccessAction::SetValue));
  assert_eq!(locked.value(), Some("2.75"));
}

#[test]
fn both_canvas_pages_share_keyboard_painting_and_fit_all_layers() {
  let mut app = App::new(Workspace::mock(), Page::Draw).unwrap();
  for _ in 1..crate::paint::MAX_LAYERS {
    app.dispatch(Action::Paint(PaintAction::AddLayer));
  }
  let frame = minimum_frame(&mut app);
  let surface = app.controls.id(&Action::Paint(PaintAction::Surface)).unwrap();
  assert!(find_node(&frame, Role::Canvas, "Drawing canvas").supports_action(AccessAction::Click));
  assert!(app.focus.request_focus(surface));
  app.key(Key::Named(NamedKey::ArrowRight), None, ModifiersState::empty(), false);
  app.key(Key::Named(NamedKey::Space), None, ModifiersState::empty(), false);

  app.dispatch(Action::Navigate(Page::EditImage));
  let _ = minimum_frame(&mut app);
  assert!(app.controls.id(&Action::Paint(PaintAction::Save)).is_some());
  assert!(app.controls.id(&Action::Paint(PaintAction::Submit(PaintTask::Prompted))).is_none());
  for region in app.controls.hit.to_flat_entries() {
    let bounds = region.bounds;
    assert!(bounds.origin.x.get() + bounds.size.width.get() <= t::WINDOW_MIN_WIDTH + t::LINE_W);
    assert!(bounds.origin.y.get() + bounds.size.height.get() <= t::WINDOW_MIN_HEIGHT + t::LINE_W);
  }
}

#[test]
fn server_tools_fit_at_minimum_size_and_unavailable_tools_cannot_submit() {
  let mut app = App::new(Workspace::mock(), Page::ToolIndex).unwrap();
  for tool in Tool::ALL {
    let page = Page::for_tool(tool);
    let frame = minimum_frame(&mut app);
    let id = app.controls.id(&Action::Navigate(page)).unwrap_or_else(|| panic!("tool missing: {tool:?}"));
    assert!(frame.access.nodes.iter().any(|(node, _)| *node == to_access_id(id)));
    app.dispatch(Action::Navigate(page));
    let _ = minimum_frame(&mut app);
    for region in app.controls.hit.to_flat_entries() {
      let bounds = region.bounds;
      assert!(
        bounds.origin.x.get() + bounds.size.width.get() <= t::WINDOW_MIN_WIDTH + t::LINE_W,
        "{tool:?} {bounds:?}"
      );
      assert!(
        bounds.origin.y.get() + bounds.size.height.get() <= t::WINDOW_MIN_HEIGHT + t::LINE_W,
        "{tool:?} {bounds:?}"
      );
    }
    assert!(app.controls.id(&Action::ToolSubmit(tool)).is_none());
    app.dispatch(Action::Navigate(Page::ToolIndex));
  }
}

#[test]
fn keyboard_picker_binds_selection_and_returns_focus_to_same_trigger() {
  let mut app = image_app();
  minimum_frame(&mut app);
  let trigger = app.focus_action(&Action::TogglePicker(Picker::Aspect)).unwrap();
  app.key(Key::Named(NamedKey::Enter), None, ModifiersState::empty(), false);
  let frame = minimum_frame(&mut app);
  let selected = frame.access.nodes.iter().find(|(id, _)| *id == frame.access.focus).unwrap();
  assert_eq!(selected.1.role(), Role::ListBoxOption);
  assert_eq!(selected.1.is_selected(), Some(true));
  let listbox = find_node(&frame, Role::ListBox, "Aspect ratio");
  assert!(listbox.children().contains(&selected.0));
  assert!(find_node(&frame, Role::ComboBox, "1:1, Aspect ratio").is_expanded().unwrap());

  app.key(Key::Named(NamedKey::ArrowDown), None, ModifiersState::empty(), false);
  let frame = minimum_frame(&mut app);
  let selected_id = selected.0;
  assert_ne!(frame.access.focus, selected_id);
  app.key(Key::Named(NamedKey::Enter), None, ModifiersState::empty(), false);
  let frame = minimum_frame(&mut app);
  assert_eq!(frame.access.focus, to_access_id(trigger));
  let (_, combo) = frame.access.nodes.iter().find(|(id, _)| *id == frame.access.focus).unwrap();
  assert_eq!(combo.is_expanded(), Some(false));
  assert_ne!(combo.label(), Some("1:1, Aspect ratio"));
}

#[test]
fn multiline_draft_and_accesskit_selection_survive_unicode_and_page_switch() {
  let mut app = image_app();
  minimum_frame(&mut app);
  app.focus_action(&Action::EditPrompt).unwrap();
  let first_line = "臺灣 e\u{301} 🌙";
  app.ime_commit(first_line);
  assert_eq!(app.workspace.model().draft(Media::Image).prompt, first_line);
  app.key(Key::Named(NamedKey::Enter), None, ModifiersState::empty(), false);
  let with_break = format!("{first_line}\n");
  assert_eq!(app.workspace.model().draft(Media::Image).prompt, with_break);

  app.dispatch(Action::Navigate(Page::Create(Media::Audio)));
  minimum_frame(&mut app);
  assert!(app.workspace.model().draft(Media::Audio).prompt.is_empty());
  app.dispatch(Action::Navigate(Page::Create(Media::Image)));
  let frame = minimum_frame(&mut app);
  assert_eq!(app.editor.text(), with_break);
  let prompt = find_node(&frame, Role::MultilineTextInput, "Prompt");
  assert_eq!(prompt.value(), Some(with_break.as_str()));
  let selection = *prompt.text_selection().unwrap();
  assert_eq!(selection.anchor, selection.focus);
  let first_run = prompt.children()[0];
  let first = frame.access.nodes.iter().find(|(id, _)| *id == first_run).unwrap();
  assert_eq!(first.1.value(), Some(with_break.as_str()));
  assert!(first.1.character_lengths().iter().any(|&len| len > 2));

  let mut anchor = selection.anchor;
  anchor.node = first_run;
  anchor.character_index = 0;
  app.access_action(ActionRequest {
    action: AccessAction::SetTextSelection,
    target: frame.access.focus,
    data: Some(ActionData::SetTextSelection(TextSelection { anchor, focus: selection.focus })),
  });
  assert_eq!(app.editor.selected_text().as_deref(), Some(with_break.as_str()));

  anchor.character_index = first.1.character_lengths().len();
  app.access_action(ActionRequest {
    action: AccessAction::SetTextSelection,
    target: frame.access.focus,
    data: Some(ActionData::SetTextSelection(TextSelection { anchor, focus: anchor })),
  });
  let frame = minimum_frame(&mut app);
  let prompt = find_node(&frame, Role::MultilineTextInput, "Prompt");
  assert_eq!(prompt.text_selection().unwrap().focus, selection.focus);
}

#[test]
fn create_controls_fit_at_minimum_with_toast_and_picker_open() {
  let mut app = image_app();
  app.workspace.model_mut().set_prompt(Media::Image, "A quiet harbor".into());
  app.dispatch(Action::Generate);
  app.open_picker(Picker::Aspect);
  let frame = minimum_frame(&mut app);
  assert!(
    frame
      .access
      .nodes
      .iter()
      .any(|(_, node)| node.label().is_some_and(|text| text.contains("No media generated")))
  );
  assert!(find_node(&frame, Role::Button, "Image").toggled() == Some(Toggled::True));
  for region in app.controls.hit.to_flat_entries() {
    let bounds = region.bounds;
    assert!(bounds.origin.x.get() >= 0.0 && bounds.origin.y.get() >= 0.0);
    assert!(bounds.origin.x.get() + bounds.size.width.get() <= t::WINDOW_MIN_WIDTH);
    assert!(bounds.origin.y.get() + bounds.size.height.get() <= t::WINDOW_MIN_HEIGHT);
  }
}

#[test]
fn sign_in_modal_preserves_the_draft_and_hides_password_from_accessibility() {
  let mut app = image_app();
  app.workspace.model_mut().set_prompt(Media::Image, "A paper boat".into());
  minimum_frame(&mut app);
  app.dispatch(Action::SignIn);
  let frame = minimum_frame(&mut app);
  assert!(find_node(&frame, Role::Dialog, "Sign in to ArtCraft").is_modal());
  assert!(frame.access.nodes.iter().all(|(_, node)| node.role() != Role::MultilineTextInput));
  app.focus_action(&Action::EditPassword).unwrap();
  let secret = "synthetic-test-input";
  app.key(Key::Character(secret), Some(secret), ModifiersState::empty(), false);

  let frame = minimum_frame(&mut app);
  let password = find_node(&frame, Role::PasswordInput, "Password");
  assert!(password.value().is_none() && password.children().is_empty());
  assert!(frame.access.nodes.iter().all(|(_, node)| {
    [node.label(), node.value(), node.description()]
      .into_iter()
      .flatten()
      .all(|part| !part.contains(secret))
  }));
  app.key(Key::Named(NamedKey::Escape), None, ModifiersState::empty(), false);
  let frame = minimum_frame(&mut app);
  assert_eq!(frame.access.focus, to_access_id(app.controls.id(&Action::SignIn).unwrap()));
  assert!(app.password.take().is_empty());
  assert_eq!(app.workspace.model().draft(Media::Image).prompt, "A paper boat");
}

#[test]
fn lightbox_arrow_navigation_and_confirmed_delete_follow_the_focused_file() {
  let mut app = App::new(Workspace::mock(), Page::Library).unwrap();
  let frame = minimum_frame(&mut app);
  let ids = app.workspace.gallery(GalleryId::Library).store.ordered_tokens();
  let open = Action::OpenMedia(GalleryId::Library, ids[0].clone());
  let hit = app.controls.id(&open).unwrap();
  let found = frame.access.nodes.iter().find(|(id, _)| *id == to_access_id(hit)).unwrap();
  assert_eq!(found.1.role(), Role::Button);
  assert!(found.1.supports_action(AccessAction::Click));
  app.access_action(ActionRequest { action: AccessAction::Click, target: to_access_id(hit), data: None });
  let frame = minimum_frame(&mut app);
  assert!(find_node(&frame, Role::Dialog, "Media preview").is_modal());
  app.key(Key::Named(NamedKey::ArrowRight), None, ModifiersState::empty(), false);
  assert!(matches!(&app.maybe_overlay, Some(Overlay::Media { token, .. }) if token == &ids[1]));
  minimum_frame(&mut app);
  app.dispatch(Action::ConfirmDelete);
  let frame = minimum_frame(&mut app);
  assert!(find_node(&frame, Role::Dialog, "Delete this file?").is_modal());
  app.key(Key::Named(NamedKey::Escape), None, ModifiersState::empty(), false);
  assert!(app.workspace.item(GalleryId::Library, &ids[1]).is_some());
  app.dispatch(Action::ConfirmDelete);
  app.dispatch(Action::DeleteMedia);
  let frame = minimum_frame(&mut app);
  assert!(app.workspace.item(GalleryId::Library, &ids[1]).is_none());
  assert!(app.workspace.item(GalleryId::Library, &ids[0]).is_some());
  assert!(app.maybe_overlay.is_none());
  assert_eq!(frame.access.focus, to_access_id(app.controls.id(&open).unwrap()));
}

#[test]
fn library_paging_places_keyboard_focus_on_the_new_page() {
  let mut app = App::new(Workspace::mock(), Page::Library).unwrap();
  minimum_frame(&mut app);
  let next = app
    .controls
    .buttons
    .iter()
    .find(|control| matches!(control.action, Action::GalleryOffset(GalleryId::Library, offset) if offset > 0))
    .unwrap();
  app.focus.request_focus(next.id);
  app.key(Key::Named(NamedKey::Enter), None, ModifiersState::empty(), false);
  let frame = minimum_frame(&mut app);
  let id = from_access_id(frame.access.focus);
  assert!(matches!(app.controls.action(id), Some(Action::OpenMedia(GalleryId::Library, _))));
}

#[test]
fn a_live_catalog_and_signed_in_title_fit_with_a_full_toolbar_at_minimum_size() {
  let user =
    SessionUser { username: "artist".into(), display_name: "Sample desktop artist".into(), ..SessionUser::default() };
  let model_name = "Detailed image model with a long name";
  let model = ModelInfo {
    id: DEFAULT_IMAGE_MODEL.into(),
    name: model_name.into(),
    prompt_supported: true,
    aspect_ratios: vec!["square".into(), "wide_sixteen_by_nine".into()],
    resolutions: vec!["one_k".into(), "two_k".into()],
    batch_sizes: vec![1, 2],
    ..ModelInfo::default()
  };
  let workspace = Workspace::from_events([
    Event::Session(Some(user)),
    Event::Credits(158),
    Event::Models(Modality::Image, Ok(vec![model])),
  ]);
  let mut app = App::new(workspace, Page::Create(Media::Image)).unwrap();
  let frame = minimum_frame(&mut app);
  assert!(find_node(&frame, Role::ComboBox, &format!("{model_name}, Model")).supports_action(AccessAction::Expand));
  assert!(find_node(&frame, Role::Button, "Sample desktop artist").supports_action(AccessAction::Click));
  assert!(frame.access.nodes.iter().any(|(_, node)| node.label() == Some("158 credits")));
  for region in app.controls.hit.to_flat_entries() {
    let bounds = region.bounds;
    assert!(bounds.origin.x.get() + bounds.size.width.get() <= t::WINDOW_MIN_WIDTH);
    assert!(bounds.origin.y.get() + bounds.size.height.get() <= t::WINDOW_MIN_HEIGHT);
  }
}

fn image_app() -> App {
  App::new(Workspace::mock(), Page::Create(Media::Image)).unwrap()
}

fn minimum_frame(app: &mut App) -> Frame {
  app.frame(t::WINDOW_MIN_WIDTH, t::WINDOW_MIN_HEIGHT, 1.0).unwrap()
}

fn find_node<'a>(frame: &'a Frame, role: Role, label: &str) -> &'a Node {
  frame
    .access
    .nodes
    .iter()
    .map(|(_, node)| node)
    .find(|node| node.role() == role && node.label() == Some(label))
    .unwrap_or_else(|| panic!("missing {role:?} {label}"))
}
