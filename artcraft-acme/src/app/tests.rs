use super::*;

use accesskit::{Node, Role, TextSelection, Toggled};

use crate::mock::MockViewModel;
use crate::view_model::Media;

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
  assert_eq!(app.model.draft(Media::Image).prompt, first_line);
  app.key(Key::Named(NamedKey::Enter), None, ModifiersState::empty(), false);
  let with_break = format!("{first_line}\n");
  assert_eq!(app.model.draft(Media::Image).prompt, with_break);

  app.dispatch(Action::Navigate(Page::Create(Media::Audio)));
  minimum_frame(&mut app);
  assert!(app.model.draft(Media::Audio).prompt.is_empty());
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
  app.model.set_prompt(Media::Image, "A quiet harbor".into());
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

fn image_app() -> App {
  App::new(Box::new(MockViewModel::new()), Page::Create(Media::Image)).unwrap()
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
