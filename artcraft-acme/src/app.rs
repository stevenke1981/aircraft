use std::time::Instant;

use accesskit::{Action as AccessAction, ActionData, ActionRequest, TreeUpdate};
use acme_accessibility::{from_access_id, to_access_id};
use acme_core::{
  ClickDetector, CursorHint, FocusManager, Logical, NodeId, Painter, Point, PointerOutcome, RetainedTree, Scene,
};
use acme_layout::{LayoutEngine, LayoutNode, LayoutSnapshot, WidgetLayoutContext};
use acme_text::FontSystem;
use acme_theme::Theme;
use acme_ui::painter_bridge::theme_color;
use acme_ui::retained_binding::bind_retained;
use acme_ui::view_bridge::widget_to_views;
use anyhow::{Context, Result, anyhow, ensure};
use cosmic_text::{Action as EditAction, Motion};
use winit::keyboard::{Key, ModifiersState, NamedKey};

use crate::editor::PromptEditor;
use crate::render::{self, Controls, Draw};
use crate::shell::{Action, Page, Shell};
use crate::theme as t;
use crate::ui::Toast;
use crate::ui::icons::Icons;
use crate::ui::text::TextSystem;
use crate::view_model::{CreationViewModel, Picker};

#[cfg(test)]
mod tests;

pub(crate) struct App {
  model: Box<dyn CreationViewModel>,
  page: Page,
  sidebar: bool,
  maximized: bool,
  maybe_picker: Option<Picker>,
  maybe_toast: Option<Toast>,
  maybe_focus_request: Option<Action>,
  theme: Theme,
  icons: Icons,
  layouts: LayoutEngine,
  layout_fonts: FontSystem,
  maybe_layout: Option<CachedLayout>,
  text: TextSystem,
  editor: PromptEditor,
  retained: RetainedTree,
  controls: Controls,
  focus: FocusManager,
  clicks: ClickDetector,
  started: Instant,
  selecting_prompt: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Effect {
  Close,
  Minimize,
  Maximize,
  OpenUrl(&'static str),
}

pub(crate) struct Frame {
  pub scene: Scene,
  pub access: TreeUpdate,
}

struct CachedLayout {
  root: LayoutNode,
  snapshot: LayoutSnapshot,
  viewport: (f32, f32),
  scale: f32,
}

impl App {
  pub fn new(model: Box<dyn CreationViewModel>, page: Page) -> Result<Self> {
    let mut text = TextSystem::new()?;
    let mut editor = PromptEditor::new(&mut text);
    if let Page::Create(media) = page {
      editor.reset(&mut text, &model.draft(media).prompt);
    }
    Ok(Self {
      model,
      page,
      sidebar: true,
      maximized: false,
      maybe_picker: None,
      maybe_toast: None,
      maybe_focus_request: None,
      theme: t::artcraft(),
      icons: Icons::new()?,
      layouts: LayoutEngine::new(),
      layout_fonts: FontSystem::new(),
      maybe_layout: None,
      text,
      editor,
      retained: RetainedTree::new(),
      controls: Controls::default(),
      focus: FocusManager::new(),
      clicks: ClickDetector::new(),
      started: Instant::now(),
      selecting_prompt: false,
    })
  }

  pub fn frame(&mut self, width: f32, height: f32, scale: f32) -> Result<Frame> {
    let node = Shell {
      page: self.page,
      sidebar: self.sidebar,
      maximized: self.maximized,
      maybe_picker: self.maybe_picker,
      maybe_toast: self.maybe_toast.as_ref(),
      model: self.model.as_ref(),
    }
    .view(width, height);
    let roots = std::slice::from_ref(&node);
    self
      .retained
      .reconcile_roots(&widget_to_views(roots))
      .map_err(|error| anyhow!("reconcile widget tree: {error:?}"))?;
    let binding = bind_retained(roots, &self.retained);
    ensure!(binding.mismatches() == 0, "could not bind the widget tree to its retained IDs");
    let mut layout = node.to_layout_with_binding(
      &binding,
      &WidgetLayoutContext {
        body_font_size: t::BODY_SIZE,
        body_line_height: t::BODY_SIZE * t::LINE_HEIGHT,
        label_font_size: t::BODY_SIZE,
        control_height: t::CONTROL_H,
        scale_factor: scale,
      },
    );
    self.text.size_text_nodes(&node, &mut layout);
    let viewport = (width, height);
    if self
      .maybe_layout
      .as_ref()
      .is_none_or(|cached| cached.viewport != viewport || cached.scale != scale || cached.root != layout)
    {
      let snapshot = self
        .layouts
        .compute_with_text(&layout, viewport, &mut self.layout_fonts, scale)
        .map_err(|error| anyhow!("compute ArtCraft layout: {error:?}"))?;
      self.maybe_layout = Some(CachedLayout { root: layout, snapshot, viewport, scale });
    }
    let cached = self.maybe_layout.as_ref().context("missing ArtCraft layout")?;
    let (layout, snapshot) = (&cached.root, &cached.snapshot);
    self.controls = Controls::collect(&node, layout, snapshot);
    self.focus.set_order(self.controls.buttons.iter().map(|item| (item.id, true)));
    if let Some(action) = self.maybe_focus_request.take()
      && let Some(item) = self.controls.buttons.iter().find(|item| item.action == action)
    {
      self.focus.request_focus(item.id);
    }
    let maybe_focus = self.focus.focused();
    let mut painter = Painter::with_clear(theme_color(t::CHROME));
    self.text.begin_frame();
    Draw {
      theme: &self.theme,
      snapshot,
      text: &mut self.text,
      editor: &mut self.editor,
      icons: &self.icons,
      scale,
      maybe_hover: self.clicks.hovered(),
      maybe_pressed: self.clicks.pressed(),
      maybe_focus,
    }
    .paint(&mut painter, &node, layout)?;
    self.text.end_frame();
    let mut access =
      render::accessibility(&node, snapshot, &binding, &self.controls, maybe_focus, self.page, self.maybe_picker);
    if let Some(prompt) = self.controls.buttons.iter().find(|item| item.action == Action::EditPrompt) {
      self.editor.add_text_ranges(&mut access, to_access_id(prompt.id));
    }
    let scene = painter.finish_checked().map_err(|error| anyhow!("assemble ArtCraft scene: {error:?}"))?;
    Ok(Frame { scene, access })
  }

  pub fn set_maximized(&mut self, value: bool) {
    self.maximized = value;
  }

  pub fn in_title_drag(&self, point: Point<Logical>) -> bool {
    self.controls.maybe_drag.is_some_and(|rect| rect.contains(point))
  }

  pub fn pointer_move(&mut self, point: Point<Logical>) -> bool {
    if self.selecting_prompt {
      self.editor.pointer(&mut self.text, point, true);
      return true;
    }
    let before = self.clicks.hovered();
    let outcomes = self.clicks.on_pointer_move(&self.controls.hit, point);
    !outcomes.is_empty() || self.clicks.hovered() != before
  }

  pub fn pointer_leave(&mut self) {
    self.clicks.on_pointer_leave();
  }

  pub fn cursor(&self, point: Point<Logical>) -> CursorHint {
    self.controls.hit.hit_test_cursor(point)
  }

  pub fn pointer_button(&mut self, pressed: bool, point: Point<Logical>) -> Option<Effect> {
    if pressed {
      let maybe_hit = self.controls.hit.hit_test(point).map(|hit| hit.id);
      if let Some(id) = maybe_hit {
        self.focus.request_focus(id);
        if self.controls.action(id) == Some(&Action::EditPrompt) {
          self.maybe_picker = None;
          self.editor.pointer(&mut self.text, point, false);
          self.selecting_prompt = true;
          return None;
        }
      } else {
        self.maybe_picker = None;
        self.focus.clear_focus();
      }
    }
    if std::mem::take(&mut self.selecting_prompt) {
      return None;
    }
    self
      .clicks
      .on_pointer_button(&self.controls.hit, 0, pressed, point, self.started.elapsed().as_secs_f64())
      .into_iter()
      .find_map(|outcome| match outcome {
        PointerOutcome::Clicked { id, .. } => self.activate(id),
        _ => None,
      })
  }

  pub fn window_blur(&mut self) {
    self.selecting_prompt = false;
    self.clicks.cancel();
    self.editor.preedit.clear();
  }

  pub fn wheel(&mut self, point: Point<Logical>, lines: i32) -> bool {
    if self.editor.bounds.contains(point) && matches!(self.page, Page::Create(_)) {
      self.editor.scroll(&mut self.text, lines);
      true
    } else {
      false
    }
  }

  pub fn editing(&self) -> bool {
    self.focus.focused().and_then(|id| self.controls.action(id)) == Some(&Action::EditPrompt)
  }

  pub fn caret(&self) -> Point<Logical> {
    self.editor.caret()
  }

  pub fn ime_preedit(&mut self, preedit: String) {
    if self.editing() {
      self.editor.preedit = preedit;
    }
  }

  pub fn ime_commit(&mut self, value: &str) {
    self.editor.preedit.clear();
    if self.editing() && self.editor.insert(&mut self.text, value) {
      self.sync_prompt();
    }
  }

  pub fn key(
    &mut self,
    key: Key<&str>,
    text: Option<&str>,
    modifiers: ModifiersState,
    repeat: bool,
  ) -> Option<Effect> {
    let shortcut = if cfg!(target_os = "macos") {
      modifiers.super_key()
    } else {
      modifiers.control_key()
    };
    match key {
      Key::Named(NamedKey::Tab) => {
        if let Some(picker) = self.maybe_picker.take() {
          self.focus_action(&Action::TogglePicker(picker));
        }
        self.focus.focus_next(modifiers.shift_key());
        self.editor.preedit.clear();
        return None;
      },
      Key::Named(NamedKey::Escape) if self.maybe_picker.is_some() => {
        self.close_picker();
        return None;
      },
      Key::Named(NamedKey::Enter) if shortcut && self.editing() && self.editor.preedit.is_empty() && !repeat => {
        return self.dispatch(Action::Generate);
      },
      _ => {},
    }
    if self.editing() {
      self.editor_key(key, text, modifiers, shortcut);
      return None;
    }
    if let Some(picker) = self.maybe_picker {
      match key {
        Key::Named(NamedKey::ArrowUp) => {
          self.picker_step(picker, true);
          return None;
        },
        Key::Named(NamedKey::ArrowDown) => {
          self.picker_step(picker, false);
          return None;
        },
        _ => {},
      }
    }
    let id = self.focus.focused()?;
    let activates = matches!(key, Key::Named(NamedKey::Enter | NamedKey::Space))
      || (key == Key::Named(NamedKey::ArrowDown)
        && matches!(self.controls.action(id), Some(Action::TogglePicker(_))));
    if activates && !repeat {
      return self.activate(id);
    }
    None
  }

  pub fn access_action(&mut self, request: ActionRequest) -> Option<Effect> {
    let id = from_access_id(request.target);
    let action = self.controls.action(id)?.clone();
    match (request.action, action) {
      (AccessAction::Focus, _) => {
        self.focus.request_focus(id);
      },
      (AccessAction::Click, action) => {
        self.focus.request_focus(id);
        return self.dispatch(action);
      },
      (AccessAction::Expand, Action::TogglePicker(picker)) if self.maybe_picker != Some(picker) => {
        self.open_picker(picker)
      },
      (AccessAction::Collapse, Action::TogglePicker(picker)) if self.maybe_picker == Some(picker) => {
        self.close_picker()
      },
      (AccessAction::SetValue, Action::EditPrompt) => {
        if let Some(ActionData::Value(text)) = request.data {
          self.editor.reset(&mut self.text, &text);
          self.sync_prompt();
        }
      },
      (AccessAction::SetTextSelection, Action::EditPrompt) => {
        if let Some(ActionData::SetTextSelection(selection)) = request.data {
          self.focus.request_focus(id);
          self.editor.set_access_selection(&selection);
        }
      },
      _ => {},
    }
    None
  }

  pub fn notify_error(&mut self, text: String) {
    self.maybe_toast = Some(Toast { text, error: true });
  }

  fn editor_key(&mut self, key: Key<&str>, printable: Option<&str>, modifiers: ModifiersState, shortcut: bool) {
    if !self.editor.preedit.is_empty() {
      return;
    }
    let changed = match key {
      Key::Character(letter) if shortcut => self.edit_shortcut(letter, modifiers.shift_key()),
      Key::Named(NamedKey::Backspace) => self.editor.edit(&mut self.text, EditAction::Backspace),
      Key::Named(NamedKey::Delete) => self.editor.edit(&mut self.text, EditAction::Delete),
      Key::Named(NamedKey::Enter) if !shortcut => self.editor.edit(&mut self.text, EditAction::Enter),
      Key::Named(named) if let Some(motion) = editor_motion(named, shortcut) => {
        self.editor.move_cursor(&mut self.text, motion, modifiers.shift_key());
        false
      },
      _ => printable
        .filter(|value| !shortcut && value.chars().all(|character| !character.is_control()))
        .is_some_and(|value| self.editor.insert(&mut self.text, value)),
    };
    if changed {
      self.sync_prompt();
    }
  }

  fn edit_shortcut(&mut self, letter: &str, shift: bool) -> bool {
    match letter.to_ascii_lowercase().as_str() {
      "a" => {
        self.editor.select_all(&mut self.text);
        false
      },
      "z" => self.editor.history(&mut self.text, shift),
      "y" => self.editor.history(&mut self.text, true),
      "c" | "x" => {
        let Some(selected) = self.editor.selected_text() else {
          return false;
        };
        let copied = arboard::Clipboard::new().and_then(|mut clipboard| clipboard.set_text(selected));
        match copied {
          Ok(()) if letter.eq_ignore_ascii_case("x") => self.editor.edit(&mut self.text, EditAction::Delete),
          Ok(()) => false,
          Err(error) => {
            self.notify_error(format!("Could not copy the prompt: {error}"));
            false
          },
        }
      },
      "v" => match arboard::Clipboard::new().and_then(|mut clipboard| clipboard.get_text()) {
        Ok(value) => self.editor.insert(&mut self.text, &value),
        Err(error) => {
          self.notify_error(format!("Could not paste text: {error}"));
          false
        },
      },
      _ => false,
    }
  }

  fn sync_prompt(&mut self) {
    if let Page::Create(media) = self.page {
      self.model.set_prompt(media, self.editor.text());
    }
  }

  fn activate(&mut self, id: NodeId) -> Option<Effect> {
    self.dispatch(self.controls.action(id)?.clone())
  }

  fn dispatch(&mut self, action: Action) -> Option<Effect> {
    if !matches!(action, Action::TogglePicker(_) | Action::Choose(_, _)) {
      self.maybe_picker = None;
    }
    if action != Action::EditPrompt {
      self.editor.preedit.clear();
    }
    match action {
      Action::Navigate(page) => {
        if page != self.page {
          self.page = page;
          self.maybe_toast = None;
          if let Page::Create(media) = page {
            self.editor.reset(&mut self.text, &self.model.draft(media).prompt);
            self.maybe_focus_request = Some(Action::EditPrompt);
          }
        }
      },
      Action::ToggleSidebar => self.sidebar = !self.sidebar,
      Action::SignIn => {
        self.maybe_toast = Some(Toast { text: "Sign-in is unavailable in the offline preview.".into(), error: false })
      },
      Action::DismissToast => {
        self.maybe_toast = None;
        if matches!(self.page, Page::Create(_)) {
          self.maybe_focus_request = Some(Action::EditPrompt);
        }
      },
      Action::Resource(resource) => return Some(Effect::OpenUrl(resource.url())),
      Action::OpenWebTool(page) => return Some(Effect::OpenUrl(page.web_url())),
      Action::Minimize => return Some(Effect::Minimize),
      Action::Maximize => return Some(Effect::Maximize),
      Action::Close => return Some(Effect::Close),
      Action::EditPrompt => {},
      Action::TogglePicker(picker) => {
        if self.maybe_picker == Some(picker) {
          self.close_picker();
        } else {
          self.open_picker(picker);
        }
      },
      Action::Choose(picker, id) => {
        if self.maybe_picker == Some(picker)
          && let Page::Create(media) = self.page
        {
          self.model.select(media, picker, &id);
          self.close_picker();
        }
      },
      Action::Generate => {
        if let Page::Create(media) = self.page {
          match self.model.generate(media) {
            Ok(text) => self.maybe_toast = Some(Toast { text, error: false }),
            Err(text) => self.notify_error(text),
          }
        }
      },
    }
    None
  }

  fn open_picker(&mut self, picker: Picker) {
    let Page::Create(media) = self.page else {
      return;
    };
    let choices = self.model.choices(media, picker);
    let maybe_choice = self
      .model
      .draft(media)
      .selections
      .get(&picker)
      .and_then(|id| choices.iter().find(|choice| &choice.id == id))
      .or_else(|| choices.first());
    if let Some(choice) = maybe_choice {
      self.maybe_picker = Some(picker);
      self.maybe_focus_request = Some(Action::Choose(picker, choice.id.clone()));
    }
  }

  fn close_picker(&mut self) {
    if let Some(picker) = self.maybe_picker.take() {
      self.maybe_focus_request = Some(Action::TogglePicker(picker));
    }
  }

  fn picker_step(&mut self, picker: Picker, reverse: bool) {
    let ids: Vec<_> = self
      .controls
      .buttons
      .iter()
      .filter(|item| matches!(item.action, Action::Choose(choice, _) if choice == picker))
      .map(|item| item.id)
      .collect();
    if ids.is_empty() {
      return;
    }
    let current = ids.iter().position(|id| Some(*id) == self.focus.focused()).unwrap_or(0);
    let next = if reverse {
      (current + ids.len() - 1) % ids.len()
    } else {
      (current + 1) % ids.len()
    };
    self.focus.request_focus(ids[next]);
  }

  fn focus_action(&mut self, action: &Action) -> Option<NodeId> {
    let id = self.controls.buttons.iter().find(|item| &item.action == action)?.id;
    self.focus.request_focus(id);
    Some(id)
  }
}

fn editor_motion(key: NamedKey, shortcut: bool) -> Option<Motion> {
  Some(match key {
    NamedKey::ArrowLeft => {
      if shortcut {
        Motion::LeftWord
      } else {
        Motion::Left
      }
    },
    NamedKey::ArrowRight => {
      if shortcut {
        Motion::RightWord
      } else {
        Motion::Right
      }
    },
    NamedKey::ArrowUp => Motion::Up,
    NamedKey::ArrowDown => Motion::Down,
    NamedKey::Home => {
      if shortcut {
        Motion::BufferStart
      } else {
        Motion::Home
      }
    },
    NamedKey::End => {
      if shortcut {
        Motion::BufferEnd
      } else {
        Motion::End
      }
    },
    NamedKey::PageUp => Motion::PageUp,
    NamedKey::PageDown => Motion::PageDown,
    _ => return None,
  })
}
