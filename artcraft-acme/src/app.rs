use std::path::PathBuf;
use std::time::Instant;

use accesskit::{Action as AccessAction, ActionData, ActionRequest, TreeUpdate};
use acme_accessibility::{from_access_id, to_access_id};
use acme_core::{
  ClickDetector, CursorHint, FocusManager, Logical, NodeId, Painter, Point, PointerOutcome, Rect, RetainedTree, Scene,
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
use crate::editor::secret::SecretEditor;
use crate::local_media::{Dialog as LocalDialog, LocalAction, LocalMedia, Mode as LocalMode};
use crate::overlay::{self, Overlay};
use crate::paint::{Dialog as PaintDialog, Paint, PaintAction, Task as PaintTask};
use crate::prompt_box::{OPTIONS_PER_PAGE, PickerMenu};
use crate::render::{self, Controls, Draw};
use crate::server_tools::{self, Tool};
use crate::shell::{Action, Page, Shell};
use crate::stage::{NumberField, Stage, StageAction, StageButton, StageDialog};
use crate::theme as t;
use crate::ui::Toast;
use crate::ui::icons::Icons;
use crate::ui::text::TextSystem;
use crate::view_model::Picker;
use crate::workspace::{Account, GalleryId, LoginStatus, Workspace, is_http_url};

#[cfg(test)]
mod tests;

pub(crate) struct App {
  workspace: Workspace,
  local_media: LocalMedia,
  paint: Paint,
  stage: Stage,
  page: Page,
  sidebar: bool,
  maximized: bool,
  closing: bool,
  maybe_picker: Option<PickerMenu>,
  maybe_overlay: Option<Overlay>,
  maybe_return_focus: Option<Action>,
  maybe_toast: Option<Toast>,
  maybe_focus_request: Option<Action>,
  maybe_gallery_focus: Option<GalleryId>,
  theme: Theme,
  icons: Icons,
  layouts: LayoutEngine,
  layout_fonts: FontSystem,
  maybe_layout: Option<CachedLayout>,
  text: TextSystem,
  editor: PromptEditor,
  username: PromptEditor,
  password: SecretEditor,
  number: PromptEditor,
  maybe_stage_edit: Option<StageEdit>,
  retained: RetainedTree,
  controls: Controls,
  focus: FocusManager,
  clicks: ClickDetector,
  started: Instant,
  maybe_selecting: Option<Input>,
  maybe_scrubbing: Option<(Rect<Logical>, u64)>,
  maybe_painting: Option<Rect<Logical>>,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Input {
  Prompt,
  Username,
  Password,
  Stage,
}

struct StageEdit {
  field: NumberField,
  original: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Effect {
  Close,
  Minimize,
  Maximize,
  OpenUrl(String),
  SaveMedia { gallery: GalleryId, token: String, filename: String },
  PickToolInput { tool: Tool, reference: bool, limit: usize },
  SaveToolOutput { tool: Tool, key: String, filename: String },
  LocalDialog(LocalDialog),
  PaintDialog(PaintDialog),
  StageDialog(StageDialog),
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
  pub fn new(workspace: Workspace, page: Page) -> Result<Self> {
    let mut text = TextSystem::new()?;
    let mut editor = PromptEditor::new(&mut text);
    if let Page::Create(media) = page {
      editor.reset(&mut text, &workspace.model().draft(media).prompt);
    } else if let Page::Server(tool) = page
      && tool.with_prompt()
    {
      editor.reset(&mut text, workspace.tool_prompt(tool));
    }
    let mut username = PromptEditor::username(&mut text);
    username.reset(&mut text, "");
    let number = PromptEditor::number(&mut text);
    Ok(Self {
      workspace,
      local_media: LocalMedia::new(),
      paint: Paint::new()?,
      stage: Stage::new()?,
      page,
      sidebar: true,
      maximized: false,
      closing: false,
      maybe_picker: None,
      maybe_overlay: None,
      maybe_return_focus: None,
      maybe_toast: None,
      maybe_focus_request: (page == Page::Stage).then_some(Action::Stage(StageAction::Viewport)),
      maybe_gallery_focus: None,
      theme: t::artcraft(),
      icons: Icons::new()?,
      layouts: LayoutEngine::new(),
      layout_fonts: FontSystem::new(),
      maybe_layout: None,
      text,
      editor,
      username,
      password: SecretEditor::new(),
      number,
      maybe_stage_edit: None,
      retained: RetainedTree::new(),
      controls: Controls::default(),
      focus: FocusManager::new(),
      clicks: ClickDetector::new(),
      started: Instant::now(),
      maybe_selecting: None,
      maybe_scrubbing: None,
      maybe_painting: None,
    })
  }

  pub fn frame(&mut self, width: f32, height: f32, scale: f32) -> Result<Frame> {
    self.advance(Instant::now());
    let node = Shell {
      page: self.page,
      sidebar: self.sidebar,
      maximized: self.maximized,
      maybe_picker: self.maybe_picker,
      maybe_toast: self.maybe_toast.as_ref(),
      maybe_overlay: self.maybe_overlay.as_ref(),
      username: &self.username.text(),
      local_media: &self.local_media,
      paint: &self.paint,
      stage: &self.stage,
    }
    .view(&mut self.workspace, width, height);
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
    let previously_focused = self.focus.focused().and_then(|id| self.controls.action(id)).cloned();
    self.controls = Controls::collect(&node, layout, snapshot);
    let maybe_stage_rect = self
      .controls
      .buttons
      .iter()
      .find(|control| control.action == Action::Stage(StageAction::Viewport))
      .map(|control| control.rect);
    self.stage.layout(maybe_stage_rect, scale);
    let modal = self.maybe_overlay.is_some();
    self.focus.set_order(self.controls.buttons.iter().filter_map(|item| {
      (!modal || !matches!(item.action, Action::Minimize | Action::Maximize | Action::Close))
        .then_some((item.id, true))
    }));
    let refresh_gallery_focus = self.maybe_gallery_focus.take_if(|id| !self.workspace.gallery(*id).store.loading);
    if let Some(gallery) = refresh_gallery_focus.filter(|id| !modal && Some(*id) == GalleryId::for_page(self.page)) {
      let first = self
        .controls
        .buttons
        .iter()
        .find(
          |control| matches!(control.action, Action::OpenMedia(id, _) | Action::DismissJob(id, _) if id == gallery),
        )
        .or_else(|| {
          self.controls.buttons.iter().find(|control| {
        matches!(control.action, Action::GalleryOffset(id, _) | Action::MoreMedia(id, _) if id == gallery)
      })
        })
        .map(|control| control.id);
      if let Some(id) = first.or_else(|| self.controls.id(&Action::Navigate(self.page))) {
        self.focus.request_focus(id);
      }
    } else if let Some(action) = self.maybe_focus_request.take() {
      let fallback = if modal {
        Action::CloseOverlay
      } else if matches!(self.page, Page::Create(_)) {
        Action::EditPrompt
      } else if self.page.is_canvas() {
        Action::Paint(PaintAction::Surface)
      } else {
        Action::Navigate(self.page)
      };
      if let Some(id) = self.controls.id(&action).or_else(|| self.controls.id(&fallback)) {
        self.focus.request_focus(id);
      }
    } else if self.focus.focused().is_none()
      && let Some(id) = previously_focused.as_ref().and_then(|action| self.controls.id(action))
    {
      self.focus.request_focus(id);
    }
    let maybe_focus = self.focus.focused();
    let mut painter = Painter::with_clear(theme_color(t::CHROME));
    self.text.begin_frame();
    Draw {
      theme: &self.theme,
      snapshot,
      text: &mut self.text,
      editor: &mut self.editor,
      username: &mut self.username,
      password: &mut self.password,
      maybe_stage_editor: self
        .maybe_stage_edit
        .as_ref()
        .map(|edit| (edit.field, &mut self.number)),
      icons: &self.icons,
      scale,
      maybe_hover: self.clicks.hovered(),
      maybe_pressed: self.clicks.pressed(),
      maybe_focus,
    }
    .paint(&mut painter, &node, layout)?;
    self.text.end_frame();
    let mut access = render::accessibility(
      &node,
      snapshot,
      &binding,
      &self.controls,
      maybe_focus,
      render::AccessView {
        page: self.page,
        maybe_picker: self.maybe_picker.map(|menu| menu.picker),
        maybe_dialog: self.maybe_overlay.as_ref().map(Overlay::name),
      },
    );
    if let Some(prompt) = self.controls.buttons.iter().find(|item| item.action == Action::EditPrompt) {
      self.editor.add_text_ranges(&mut access, to_access_id(prompt.id));
    }
    if let Some(edit) = &self.maybe_stage_edit
      && let Some(id) = self
        .controls
        .id(&Action::Stage(StageAction::Edit(edit.field)))
        .filter(|id| Some(*id) == maybe_focus)
    {
      self.number.add_text_ranges(&mut access, to_access_id(id));
      if let Some((_, field)) = access.nodes.iter_mut().find(|(node, _)| *node == to_access_id(id)) {
        field.set_value(self.number.text());
      }
    }
    let scene = painter
      .finish_checked()
      .map_err(|error| anyhow!("assemble ArtCraft scene: {error:?}"))?;
    Ok(Frame { scene, access })
  }

  pub fn advance(&mut self, now: Instant) {
    self.workspace.frame(self.page, now);
    let stage_scene = self.stage.scene_generation();
    let capture_pending = self.stage.capture_pending();
    self.stage.poll();
    if capture_pending
      && !self.stage.capture_pending()
      && self.page == Page::Stage
      && (self.focus.focused().and_then(|id| self.controls.action(id)) == Some(&Action::Stage(StageAction::CancelCapture))
        || self.maybe_focus_request == Some(Action::Stage(StageAction::CancelCapture)))
    {
      self.maybe_focus_request = Some(Action::Stage(self.stage.capture_focus()));
    }
    if stage_scene != self.stage.scene_generation() {
      self.maybe_stage_edit = None;
      self.maybe_selecting = None;
      self.number.preedit.clear();
      if self.page == Page::Stage && self.maybe_overlay.is_none() {
        self.maybe_focus_request = Some(Action::Stage(StageAction::Viewport));
      }
    }
    self.local_media.frame(
      self
        .page
        .local_mode()
        .filter(|_| !self.closing && self.maybe_overlay.is_none()),
      now,
    );
    let canvas_visible = self.page.is_canvas() && !self.closing && self.maybe_overlay.is_none();
    if let Some(request) = self.paint.frame(canvas_visible)
      && !self.closing
    {
      self.workspace.submit_canvas(request, now);
    }
    if let Some(notice) = self.workspace.maybe_notice.take() {
      self.maybe_toast = Some(notice);
    }
    match &self.maybe_overlay {
      Some(Overlay::SignIn) if matches!(self.workspace.account, Account::SignedIn(_)) => self.close_overlay(),
      Some(Overlay::Media { gallery, token, .. }) if self.workspace.item(*gallery, token).is_none() => {
        self.close_overlay()
      },
      _ => {},
    }
  }

  pub fn deadline(&self, now: Instant) -> Option<Instant> {
    self
      .workspace
      .deadline(now)
      .into_iter()
      .chain(self.local_media.deadline(now))
      .chain(self.paint.deadline(now))
      .chain(self.stage.deadline(now))
      .min()
  }

  pub fn screenshot_ready(&self) -> Result<bool> {
    if self.page == Page::Stage && self.maybe_overlay.is_none() {
      self
        .stage
        .screenshot_ready()
        .map_err(|error| anyhow!("3D Stage screenshot: {error}"))
    } else {
      Ok(true)
    }
  }

  pub fn request_stage_frame(&mut self) {
    if !self.closing {
      self.stage.request_frame();
    }
  }

  pub fn frame_presented(&mut self) {
    if self.page == Page::Stage {
      self.stage.frame_presented();
    }
  }

  pub fn request_close(&mut self) {
    self.finish_stage_edit();
    self.stage.cancel_gesture();
    self.closing = true;
    self.maybe_scrubbing = None;
    self.maybe_painting = None;
    self.paint.finish_stroke();
    if self.local_media.still_working() || self.paint.still_working() || self.stage.project_busy() || self.stage.capture_pending() {
      self.maybe_toast = Some(Toast {
        text: "Finishing local work before closing…".into(),
        error: false,
      });
    }
  }

  pub fn can_close(&self) -> bool {
    self.closing
      && !self.local_media.still_working()
      && !self.paint.still_working()
      && !self.stage.project_busy()
      && !self.stage.capture_pending()
  }

  pub fn open_stage_project(&mut self, path: PathBuf) {
    self.stage.open_project(path);
  }

  pub fn stage_preview_for_diagnostics(&mut self) {
    self.stage.preview_for_diagnostics();
  }

  pub fn stage_project_name(&self) -> Option<&str> {
    self.stage.project_name()
  }

  pub fn stage_dialog_result(&mut self, dialog: StageDialog, path: PathBuf) {
    match dialog {
      StageDialog::Import => {
        self.stage.import_glb(path, None);
      },
      StageDialog::OpenProject => self.stage.open_project(path),
      StageDialog::SaveProject => self.stage.save_project(path),
      StageDialog::CapturePng => {
        self.stage.capture_png(path);
        let action = if self.stage.capture_pending() { StageAction::CancelCapture } else { self.stage.capture_focus() };
        self.maybe_focus_request = Some(Action::Stage(action));
      },
    }
  }

  pub fn stage_dialog_cancelled(&mut self, dialog: StageDialog) {
    if dialog == StageDialog::CapturePng {
      self.stage.capture_dialog_cancelled();
      self.maybe_focus_request = Some(Action::Stage(self.stage.capture_focus()));
    }
  }

  pub fn can_drop_stage_file(&self) -> bool {
    self.page == Page::Stage && self.maybe_overlay.is_none() && !self.closing
  }

  pub fn drop_stage_file(&mut self, path: PathBuf, at: Point<Logical>) {
    if self.can_drop_stage_file() {
      self.finish_stage_edit();
      if self.stage.import_glb(path, Some(at)) {
        self.focus_action(&Action::Stage(StageAction::Viewport));
      }
    }
  }

  pub fn open_paint_image(&mut self, path: PathBuf) {
    self.paint.open(path);
  }

  pub fn save_paint_image(&mut self, path: PathBuf) {
    self.paint.save(path);
  }

  pub fn open_local_media(&mut self, mode: LocalMode, files: Vec<PathBuf>) {
    self.local_media.open(mode, files);
  }

  pub fn save_local_media(&mut self, mode: LocalMode, path: PathBuf) {
    self.local_media.save(mode, path);
  }

  pub fn save_media(&mut self, gallery: GalleryId, token: &str, path: PathBuf) {
    self.workspace.download(gallery, token, path);
  }

  pub fn choose_tool_files(&mut self, tool: Tool, reference: bool, files: Vec<PathBuf>) {
    self.workspace.tool_select_files(tool, reference, files);
  }

  pub fn save_tool_output(&mut self, tool: Tool, key: &str, path: PathBuf) {
    self.workspace.save_tool_output(tool, key, path);
  }

  pub fn set_maximized(&mut self, value: bool) {
    self.maximized = value;
  }

  pub fn in_title_drag(&self, point: Point<Logical>) -> bool {
    self.controls.maybe_drag.is_some_and(|rect| rect.contains(point))
  }

  pub fn pointer_move(&mut self, point: Point<Logical>) -> bool {
    if self.stage.pointer_move(point) {
      return true;
    }
    if self.paint_at(point) {
      return true;
    }
    if self.scrub_at(point) {
      return true;
    }
    if let Some(input) = self.maybe_selecting {
      self.move_text_pointer(input, point, true);
      return true;
    }
    let before = self.clicks.hovered();
    let outcomes = self.clicks.on_pointer_move(&self.controls.hit, point);
    !outcomes.is_empty() || self.clicks.hovered() != before
  }

  pub fn pointer_leave(&mut self) {
    self.paint.pause_stroke();
    self.clicks.on_pointer_leave();
  }

  pub fn cursor(&self, point: Point<Logical>) -> CursorHint {
    self.controls.hit.hit_test_cursor(point)
  }

  pub fn over_paint_canvas(&self, point: Point<Logical>) -> bool {
    self.maybe_painting.is_some()
      || (self.page.is_canvas()
        && self.controls.hit.hit_test(point).and_then(|hit| self.controls.action(hit.id))
          == Some(&Action::Paint(PaintAction::Surface)))
  }

  pub fn pointer_button(&mut self, pressed: bool, point: Point<Logical>) -> Option<Effect> {
    if self.closing {
      return None;
    }
    if self.stage_button(StageButton::Select, pressed, point) {
      return None;
    }
    if !pressed && self.paint_at(point) {
      self.maybe_painting = None;
      self.paint.finish_stroke();
      return None;
    }
    if pressed {
      let maybe_hit = self.controls.hit.hit_test(point).map(|hit| hit.id);
      if matches!(
        maybe_hit.and_then(|id| self.controls.action(id)),
        Some(Action::Stage(StageAction::CapturePng | StageAction::RetryCapture))
      ) && !self.commit_stage_edit() {
        return None;
      }
      self.finish_stage_edit_if_leaving(maybe_hit);
      if let Some(id) = maybe_hit {
        if let Some(control) = self.controls.buttons.iter().find(|control| control.id == id)
          && control.action == Action::Paint(PaintAction::Surface)
        {
          self.focus.request_focus(id);
          self.editor.preedit.clear();
          if self.paint.start_pointer(control.rect, point) {
            self.maybe_painting = Some(control.rect);
          }
          return None;
        }
        if let Some(control) = self.controls.buttons.iter().find(|control| control.id == id)
          && let Action::Local(LocalAction::Scrub { duration, .. }) = control.action
        {
          self.focus.request_focus(id);
          self.maybe_scrubbing = Some((control.rect, duration));
          self.scrub_at(point);
          return None;
        }
        if self.focus.request_focus(id)
          && !self.sync_stage_edit()
          && let Some(input) = self.editing_input()
        {
          self.maybe_picker = None;
          self.move_text_pointer(input, point, false);
          self.maybe_selecting = Some(input);
          return None;
        }
        if self.editing_input() == Some(Input::Stage) {
          return None;
        }
      } else {
        self.maybe_picker = None;
        self.focus.clear_focus();
      }
    }
    if self.maybe_scrubbing.is_some() {
      self.scrub_at(point);
      self.maybe_scrubbing = None;
      return None;
    }
    if self.maybe_selecting.take().is_some() {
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
    self.maybe_selecting = None;
    self.maybe_scrubbing = None;
    self.maybe_painting = None;
    self.paint.finish_stroke();
    self.stage.cancel_gesture();
    self.clicks.cancel();
    self.editor.preedit.clear();
    self.username.preedit.clear();
    self.number.preedit.clear();
  }

  pub fn stage_button(&mut self, button: StageButton, pressed: bool, point: Point<Logical>) -> bool {
    if self.closing || self.page != Page::Stage || self.maybe_overlay.is_some() {
      return false;
    }
    if pressed {
      let maybe_hit = self.controls.hit.hit_test(point).map(|hit| hit.id);
      if !maybe_hit.is_some_and(|id| self.controls.action(id) == Some(&Action::Stage(StageAction::Viewport))) {
        return false;
      }
      self.finish_stage_edit();
      self.focus_action(&Action::Stage(StageAction::Viewport));
      self.clicks.cancel();
    }
    self.stage.pointer_button(button, pressed, point)
  }

  pub fn wheel(&mut self, point: Point<Logical>, lines: i32) -> bool {
    if self.maybe_overlay.is_none()
      && self.editor.bounds.contains(point)
      && (self.page.is_canvas()
        || matches!(self.page, Page::Create(_))
        || matches!(self.page, Page::Server(tool) if tool.with_prompt()))
    {
      self.editor.scroll(&mut self.text, lines);
      true
    } else {
      false
    }
  }

  pub fn stage_wheel(&mut self, point: Point<Logical>, steps: f32) -> bool {
    self.page == Page::Stage && self.maybe_overlay.is_none() && self.stage.wheel(point, steps)
  }

  pub fn editing(&self) -> bool {
    matches!(
      self.editing_input(),
      Some(Input::Prompt | Input::Username | Input::Stage)
    )
  }

  pub fn caret(&self) -> Point<Logical> {
    match self.editing_input() {
      Some(Input::Username) => self.username.caret(),
      Some(Input::Stage) => self.number.caret(),
      _ => self.editor.caret(),
    }
  }

  pub fn ime_preedit(&mut self, preedit: String) {
    match self.editing_input() {
      Some(Input::Prompt) => self.editor.preedit = preedit,
      Some(Input::Username) => self.username.preedit = one_line(&preedit),
      Some(Input::Stage) => self.number.preedit = one_line(&preedit),
      _ => {},
    }
  }

  pub fn ime_commit(&mut self, value: &str) {
    self.editor.preedit.clear();
    self.username.preedit.clear();
    self.number.preedit.clear();
    match self.editing_input() {
      Some(Input::Prompt) if self.editor.insert(&mut self.text, value) => self.sync_prompt(),
      Some(Input::Username) => {
        self.username.insert(&mut self.text, &one_line(value));
      },
      Some(Input::Stage) => {
        self.number.insert(&mut self.text, &one_line(value));
      },
      _ => {},
    }
  }

  pub fn key(
    &mut self,
    key: Key<&str>,
    text: Option<&str>,
    modifiers: ModifiersState,
    repeat: bool,
  ) -> Option<Effect> {
    if self.closing {
      return None;
    }
    let shortcut = if cfg!(target_os = "macos") {
      modifiers.super_key()
    } else {
      modifiers.control_key()
    };
    if self.page == Page::Stage
      && self.maybe_overlay.is_none()
      && shortcut
      && !repeat
      && let Key::Character(letter) = &key
    {
      let action = match letter.to_ascii_lowercase().as_str() {
        "o" => Some(StageAction::OpenProject),
        "s" => Some(StageAction::SaveProject),
        _ => None,
      };
      if let Some(action) = action {
        return self.dispatch(Action::Stage(action));
      }
    }
    match key {
      Key::Named(NamedKey::Tab) => {
        self.finish_stage_edit();
        let target = self
          .focus
          .focus_next(modifiers.shift_key())
          .and_then(|id| self.controls.action(id));
        if self.maybe_picker.is_some()
          && !matches!(target, Some(Action::Choose(_, _) | Action::PickerOffset(_) | Action::TogglePicker(_)))
        {
          self.maybe_picker = None;
        }
        self.editor.preedit.clear();
        self.username.preedit.clear();
        self.sync_stage_edit();
        return None;
      },
      Key::Named(NamedKey::Escape) if self.maybe_overlay.is_some() => {
        if matches!(self.maybe_overlay, Some(Overlay::Media { confirm_delete: true, .. })) {
          return self.dispatch(Action::CancelDelete);
        }
        self.close_overlay();
        return None;
      },
      Key::Named(NamedKey::Escape) if self.maybe_picker.is_some() => {
        self.close_picker();
        return None;
      },
      Key::Named(NamedKey::Escape) if self.maybe_stage_edit.is_some() => {
        self.maybe_stage_edit = None;
        self.number.preedit.clear();
        self.focus_action(&Action::Stage(StageAction::Viewport));
        return None;
      },
      Key::Named(NamedKey::Enter) if !repeat && self.maybe_stage_edit.is_some() && self.number.preedit.is_empty() => {
        if self.commit_stage_edit() {
          self.finish_stage_edit();
          self.focus_action(&Action::Stage(StageAction::Viewport));
        }
        return None;
      },
      Key::Named(NamedKey::Enter)
        if shortcut && self.editing_input() == Some(Input::Prompt) && self.editor.preedit.is_empty() && !repeat =>
      {
        let action = if self.page.is_canvas() {
          Action::Paint(PaintAction::Submit(PaintTask::Prompted))
        } else {
          Action::Generate
        };
        return self.dispatch(action);
      },
      Key::Named(NamedKey::Enter)
        if !repeat && self.editing_input() == Some(Input::Username) && self.username.preedit.is_empty() =>
      {
        self.focus_action(&Action::EditPassword);
        return None;
      },
      Key::Named(NamedKey::Enter) if !repeat && self.editing_input() == Some(Input::Password) => {
        return self.dispatch(Action::SubmitPassword);
      },
      Key::Named(NamedKey::ArrowLeft | NamedKey::ArrowRight)
        if !repeat && matches!(self.maybe_overlay, Some(Overlay::Media { confirm_delete: false, .. })) =>
      {
        self.step_media(key == Key::Named(NamedKey::ArrowLeft));
        return None;
      },
      _ => {},
    }
    if self.maybe_overlay.is_none()
      && let Some(mode) = self.page.local_mode()
    {
      let action = match key {
        Key::Character(letter) if shortcut && mode == LocalMode::Editor && letter.eq_ignore_ascii_case("z") => {
          Some(if modifiers.shift_key() { LocalAction::Redo } else { LocalAction::Undo })
        },
        Key::Named(NamedKey::ArrowLeft | NamedKey::ArrowRight)
          if matches!(
            self.focus.focused().and_then(|id| self.controls.action(id)),
            Some(Action::Local(LocalAction::Scrub { .. }))
          ) =>
        {
          Some(LocalAction::Step(if key == Key::Named(NamedKey::ArrowLeft) { -100 } else { 100 }))
        },
        _ => None,
      };
      if let Some(action) = action {
        return self.dispatch(Action::Local(action));
      }
    }
    if let Some(input) = self.editing_input() {
      if input == Input::Password {
        self.password_key(key, text, modifiers.shift_key(), shortcut);
      } else {
        self.editor_key(input, key, text, modifiers.shift_key(), shortcut);
      }
      return None;
    }
    if self.page == Page::Stage && self.maybe_overlay.is_none() {
      let focused = self.focus.focused().and_then(|id| self.controls.action(id));
      if let (Some(Action::Stage(StageAction::Select(id))), Key::Named(key)) = (focused, &key)
        && !shortcut
        && !modifiers.alt_key()
        && let Some(next) = self.stage.step_outliner(id, *key)
      {
        self.maybe_focus_request = Some(Action::Stage(StageAction::Select(next)));
        return None;
      }
      let viewport_focused = focused == Some(&Action::Stage(StageAction::Viewport));
      if self.stage.key(&key, modifiers, shortcut, repeat, viewport_focused) {
        return None;
      }
    }
    if self.maybe_overlay.is_none() && self.page.is_canvas() {
      if let Key::Character(letter) = key
        && shortcut
        && letter.eq_ignore_ascii_case("z")
      {
        let action = if modifiers.shift_key() { PaintAction::Redo } else { PaintAction::Undo };
        return self.dispatch(Action::Paint(action));
      }
      if self.focus.focused().and_then(|id| self.controls.action(id)) == Some(&Action::Paint(PaintAction::Surface)) {
        let step = if modifiers.shift_key() { 1 } else { 12 };
        let offset = match key {
          Key::Named(NamedKey::ArrowUp) => Some((0, -step)),
          Key::Named(NamedKey::ArrowDown) => Some((0, step)),
          Key::Named(NamedKey::ArrowLeft) => Some((-step, 0)),
          Key::Named(NamedKey::ArrowRight) => Some((step, 0)),
          _ => None,
        };
        if let Some((dx, dy)) = offset {
          self.paint.move_cursor(dx, dy);
          return None;
        }
      }
    }
    if let Some(menu) = self.maybe_picker {
      match key {
        Key::Named(NamedKey::ArrowUp) => {
          self.picker_step(menu, true);
          return None;
        },
        Key::Named(NamedKey::ArrowDown) => {
          self.picker_step(menu, false);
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
      (AccessAction::SetValue, Action::Local(LocalAction::Scrub { .. })) => {
        if let Some(ActionData::NumericValue(seconds)) = request.data
          && seconds.is_finite()
        {
          return self.dispatch(Action::Local(LocalAction::Seek((seconds.max(0.0) * 1000.0).round() as u64)));
        }
      },
      (AccessAction::Increment | AccessAction::Decrement, Action::Local(LocalAction::Scrub { .. })) => {
        return self.dispatch(Action::Local(LocalAction::Step(if request.action == AccessAction::Increment {
          100
        } else {
          -100
        })));
      },
      (AccessAction::Focus, _) => {
        self.finish_stage_edit_if_leaving(Some(id));
        self.focus.request_focus(id);
        self.sync_stage_edit();
      },
      (AccessAction::Click, Action::Stage(StageAction::Edit(_))) => {
        self.finish_stage_edit_if_leaving(Some(id));
        self.focus.request_focus(id);
        self.sync_stage_edit();
      },
      (AccessAction::Click, action) => {
        self.focus.request_focus(id);
        return self.dispatch(action);
      },
      (AccessAction::Expand, Action::TogglePicker(picker)) if self.open_picker_kind() != Some(picker) => {
        self.open_picker(picker)
      },
      (AccessAction::Collapse, Action::TogglePicker(picker)) if self.open_picker_kind() == Some(picker) => {
        self.close_picker()
      },
      (AccessAction::SetValue, Action::EditPrompt) => {
        if let Some(ActionData::Value(text)) = request.data {
          self.editor.reset(&mut self.text, &text);
          self.sync_prompt();
        }
      },
      (AccessAction::SetValue, Action::EditUsername) => {
        if let Some(ActionData::Value(text)) = request.data {
          self.username.reset(&mut self.text, &one_line(&text));
        }
      },
      (AccessAction::SetValue, Action::Stage(StageAction::Edit(field))) => {
        self.finish_stage_edit_if_leaving(Some(id));
        let value = match request.data {
          Some(ActionData::Value(value)) => Some(value.into_string()),
          Some(ActionData::NumericValue(value)) => Some(value.to_string()),
          _ => None,
        };
        if let Some(value) = value {
          self.stage.cancel_gesture();
          if self.stage.set_number(field, &value)
            && let Some(edit) = &mut self.maybe_stage_edit
            && let Some(value) = self.stage.field_value(field)
          {
            edit.original = value;
            self.number.reset(&mut self.text, &edit.original);
          }
        }
      },
      (AccessAction::SetTextSelection, Action::EditPrompt) => {
        if let Some(ActionData::SetTextSelection(selection)) = request.data {
          self.focus.request_focus(id);
          self.editor.set_access_selection(&selection);
        }
      },
      (AccessAction::SetTextSelection, Action::Stage(StageAction::Edit(_))) => {
        if let Some(ActionData::SetTextSelection(selection)) = request.data {
          self.finish_stage_edit_if_leaving(Some(id));
          self.focus.request_focus(id);
          self.sync_stage_edit();
          self.number.set_access_selection(&selection);
        }
      },
      _ => {},
    }
    None
  }

  pub fn notify_error(&mut self, text: String) {
    self.maybe_toast = Some(Toast { text, error: true });
  }

  fn editing_input(&self) -> Option<Input> {
    match self.controls.action(self.focus.focused()?)? {
      Action::EditPrompt => Some(Input::Prompt),
      Action::EditUsername => Some(Input::Username),
      Action::EditPassword => Some(Input::Password),
      Action::Stage(StageAction::Edit(field))
        if self.maybe_stage_edit.as_ref().is_some_and(|edit| edit.field == *field) =>
      {
        Some(Input::Stage)
      },
      _ => None,
    }
  }

  fn move_text_pointer(&mut self, input: Input, point: Point<Logical>, drag: bool) {
    match input {
      Input::Prompt => self.editor.pointer(&mut self.text, point, drag),
      Input::Username => self.username.pointer(&mut self.text, point, drag),
      Input::Password => self.password.pointer(point, drag),
      Input::Stage => self.number.pointer(&mut self.text, point, drag),
    }
  }

  fn editor_key(&mut self, input: Input, key: Key<&str>, printable: Option<&str>, shift: bool, shortcut: bool) {
    let editor = match input {
      Input::Username => &mut self.username,
      Input::Stage => &mut self.number,
      _ => &mut self.editor,
    };
    if !editor.preedit.is_empty() {
      return;
    }
    let changed = match key {
      Key::Character(letter) if shortcut => match edit_shortcut(editor, &mut self.text, input, letter, shift) {
        Ok(changed) => changed,
        Err(error) => {
          self.notify_error(error);
          false
        },
      },
      Key::Named(NamedKey::Backspace) => editor.edit(&mut self.text, EditAction::Backspace),
      Key::Named(NamedKey::Delete) => editor.edit(&mut self.text, EditAction::Delete),
      Key::Named(NamedKey::Enter) if !shortcut && input == Input::Prompt => {
        editor.edit(&mut self.text, EditAction::Enter)
      },
      Key::Named(named) if let Some(motion) = editor_motion(named, shortcut) => {
        editor.move_cursor(&mut self.text, motion, shift);
        false
      },
      _ => printable
        .filter(|value| !shortcut && value.chars().all(|character| !character.is_control()))
        .is_some_and(|value| editor.insert(&mut self.text, value)),
    };
    if changed && input == Input::Prompt {
      self.sync_prompt();
    }
  }

  fn password_key(&mut self, key: Key<&str>, printable: Option<&str>, shift: bool, shortcut: bool) {
    match key {
      Key::Character(letter) if shortcut && letter.eq_ignore_ascii_case("a") => self.password.select_all(),
      Key::Character(letter) if shortcut && letter.eq_ignore_ascii_case("v") => match read_clipboard() {
        Ok(value) => self.password.insert(&value),
        Err(error) => self.notify_error(error),
      },
      Key::Named(NamedKey::Backspace | NamedKey::Delete) => {
        self.password.delete(key == Key::Named(NamedKey::Backspace))
      },
      Key::Named(NamedKey::ArrowLeft | NamedKey::ArrowRight) => {
        self.password.move_by(key == Key::Named(NamedKey::ArrowLeft), shift)
      },
      Key::Named(NamedKey::Home | NamedKey::End) => {
        self.password.move_to_end(key == Key::Named(NamedKey::Home), shift)
      },
      _ if !shortcut => {
        if let Some(value) = printable {
          self.password.insert(value);
        }
      },
      _ => {},
    }
  }

  fn sync_prompt(&mut self) {
    if let Page::Create(media) = self.page {
      self.workspace.model_mut().set_prompt(media, self.editor.text());
    } else if let Page::Server(tool) = self.page
      && tool.with_prompt()
    {
      self.workspace.set_tool_prompt(tool, self.editor.text());
    } else if self.page.is_canvas() {
      self.paint.set_prompt(self.editor.text());
    }
  }

  fn scrub_at(&mut self, point: Point<Logical>) -> bool {
    let (Some((rect, duration)), Some(mode)) = (self.maybe_scrubbing, self.page.local_mode()) else {
      return false;
    };
    let left = rect.origin.x.get() + t::XS;
    let width = (rect.size.width.get() - t::XS * 2.0).max(1.0);
    let fraction = ((point.x.get() - left) / width).clamp(0.0, 1.0);
    self.local_media.activate(
      mode,
      LocalAction::Seek((f64::from(fraction) * duration as f64).round() as u64),
      Instant::now(),
    );
    true
  }

  fn paint_at(&mut self, point: Point<Logical>) -> bool {
    let Some(previous) = self.maybe_painting else {
      return false;
    };
    let current = self.controls.buttons.iter().find(|control| control.action == Action::Paint(PaintAction::Surface));
    if let Some(control) = current {
      if control.rect != previous {
        self.paint.pause_stroke();
        self.maybe_painting = Some(control.rect);
      }
      self.paint.move_pointer(control.rect, point);
    } else {
      self.maybe_painting = None;
      self.paint.finish_stroke();
    }
    true
  }

  fn activate(&mut self, id: NodeId) -> Option<Effect> {
    self.dispatch(self.controls.action(id)?.clone())
  }

  fn dispatch(&mut self, action: Action) -> Option<Effect> {
    if self.closing {
      return None;
    }
    if matches!(action, Action::Stage(StageAction::CapturePng | StageAction::RetryCapture)) && !self.commit_stage_edit() {
      return None;
    }
    if !matches!(action, Action::TogglePicker(_) | Action::Choose(_, _) | Action::PickerOffset(_)) {
      self.maybe_picker = None;
    }
    if action != Action::EditPrompt {
      self.editor.preedit.clear();
    }
    if action != Action::EditUsername {
      self.username.preedit.clear();
    }
    if !matches!(action, Action::Stage(StageAction::Edit(_))) {
      self.finish_stage_edit();
    }
    match action {
      Action::Navigate(page) => {
        if page != self.page {
          self.maybe_gallery_focus = None;
          self.maybe_painting = None;
          self.paint.finish_stroke();
          self.stage.cancel_gesture();
          self.page = page;
          self.maybe_toast = None;
          if let Page::Create(media) = page {
            self.editor.reset(&mut self.text, &self.workspace.model().draft(media).prompt);
            self.maybe_focus_request = Some(Action::EditPrompt);
          } else if let Page::Server(tool) = page
            && tool.with_prompt()
          {
            self.editor.reset(&mut self.text, self.workspace.tool_prompt(tool));
          } else if page.is_canvas() {
            self.editor.reset(&mut self.text, self.paint.prompt());
            self.maybe_focus_request = Some(Action::Paint(PaintAction::Surface));
          } else if page == Page::Stage {
            self.maybe_focus_request = Some(Action::Stage(StageAction::Viewport));
          }
        }
      },
      Action::ToggleSidebar => self.sidebar = !self.sidebar,
      Action::SignIn => {
        let overlay = if matches!(self.workspace.account, Account::SignedIn(_)) {
          Overlay::Account
        } else {
          Overlay::SignIn
        };
        self.open_overlay(overlay, Action::SignIn);
      },
      Action::CloseOverlay => self.close_overlay(),
      Action::SignInBrowser => {
        self.password.take();
        self.maybe_toast = None;
        self.workspace.sign_in_browser();
        if self.workspace.login.busy() {
          self.maybe_focus_request = Some(Action::CloseOverlay);
        }
      },
      Action::SubmitPassword => {
        self.maybe_toast = None;
        self.workspace.sign_in_password(self.username.text(), self.password.take());
        self.maybe_focus_request =
          Some(if self.workspace.login.busy() { Action::CloseOverlay } else { Action::EditPassword });
      },
      Action::OpenApproval => {
        if let LoginStatus::Browser(Some(approval)) = &self.workspace.login
          && is_http_url(&approval.url)
        {
          return Some(Effect::OpenUrl(approval.url.clone()));
        }
      },
      Action::CopyApproval => {
        if let LoginStatus::Browser(Some(approval)) = &self.workspace.login {
          self.copy(approval.code.clone(), "Sign-in code copied.");
        }
      },
      Action::DismissToast => {
        self.maybe_toast = None;
        if self.maybe_overlay.is_some() {
          self.maybe_focus_request = Some(Action::CloseOverlay);
        } else if matches!(self.page, Page::Create(_)) {
          self.maybe_focus_request = Some(Action::EditPrompt);
        }
      },
      Action::Resource(resource) => return Some(Effect::OpenUrl(resource.url().into())),
      Action::OpenWebTool(page) => return Some(Effect::OpenUrl(page.web_url().into())),
      Action::Stage(action) if self.page == Page::Stage && self.maybe_overlay.is_none() => match action {
        StageAction::ImportGlb => return Some(Effect::StageDialog(StageDialog::Import)),
        StageAction::OpenProject if !self.stage.project_busy() => {
          return Some(Effect::StageDialog(StageDialog::OpenProject));
        },
        StageAction::SaveProject if !self.stage.project_busy() => {
          return Some(Effect::StageDialog(StageDialog::SaveProject));
        },
        StageAction::CapturePng | StageAction::RetryCapture if self.stage.can_capture() => {
          return Some(Effect::StageDialog(StageDialog::CapturePng));
        },
        StageAction::RetryAsset(id) => {
          self.stage.activate(StageAction::RetryAsset(id.clone()));
          self.maybe_focus_request = Some(Action::Stage(StageAction::Select(id)));
        },
        action => self.stage.activate(action),
      },
      Action::Stage(_) => {},
      Action::Minimize => return Some(Effect::Minimize),
      Action::Maximize => return Some(Effect::Maximize),
      Action::Close => return Some(Effect::Close),
      Action::EditPrompt | Action::EditUsername | Action::EditPassword => {},
      Action::TogglePicker(picker) => {
        if self.open_picker_kind() == Some(picker) {
          self.close_picker();
        } else {
          self.open_picker(picker);
        }
      },
      Action::Choose(picker, id) => {
        if self.open_picker_kind() == Some(picker)
          && let Page::Create(media) = self.page
        {
          self.workspace.model_mut().select(media, picker, &id);
          self.close_picker();
        }
      },
      Action::PickerOffset(index) => self.focus_option(index),
      Action::Generate => {
        if let Page::Create(media) = self.page {
          if let Some(problem) = self.workspace.generate_problem(media) {
            self.notify_error(problem.into());
          } else if !self.workspace.is_mock() && matches!(self.workspace.account, Account::SignedOut) {
            self.open_overlay(Overlay::SignIn, Action::Generate);
          } else {
            self.workspace.generate(media);
          }
        } else if let Page::Server(tool) = self.page {
          self.workspace.tool_submit(tool, Instant::now());
        }
      },
      Action::ToolPick(tool, reference) => {
        let limit = if reference { 1 } else { self.workspace.tool_upload_limit(tool) };
        return Some(Effect::PickToolInput { tool, reference, limit });
      },
      Action::ToolSetting(tool, setting) => self.workspace.tool_setting(tool, setting),
      Action::ToolSubmit(tool) => self.workspace.tool_submit(tool, Instant::now()),
      Action::Local(action) => {
        if let Some(mode) = self.page.local_mode() {
          return self.local_media.activate(mode, action, Instant::now()).map(Effect::LocalDialog);
        }
      },
      Action::Paint(action) if self.page.is_canvas() => {
        if let PaintAction::Submit(task) = action {
          if self.workspace.can_submit_canvas() {
            self.paint.prepare(task);
          }
        } else {
          return self.paint.activate(action).map(Effect::PaintDialog);
        }
      },
      Action::Paint(_) => {},
      Action::ToolOpen(tool, key) => {
        if let Some(file) = self.workspace.tool_output(tool, &key) {
          if tool == Tool::Canvas && self.workspace.item(GalleryId::Library, &file.token).is_some() {
            let token = file.token.clone();
            self.workspace.request_prompt(GalleryId::Library, &token, Instant::now());
            self.open_overlay(
              Overlay::Media { gallery: GalleryId::Library, token, confirm_delete: false },
              Action::ToolOpen(tool, key),
            );
            return None;
          }
          return Some(Effect::OpenUrl(file.media_links.cdn_url.clone()));
        }
      },
      Action::ToolDownload(tool, key) => {
        if let Some(file) = self.workspace.tool_output(tool, &key) {
          let ext = server_tools::extension(&file.media_links.cdn_url)
            .or_else(|| file.media_type.bytes().all(|ch| ch.is_ascii_alphanumeric()).then(|| file.media_type.clone()))
            .filter(|ext| !ext.is_empty() && ext.len() <= 8);
          let filename = ext.map_or_else(|| tool.slug().to_owned(), |ext| format!("{}.{ext}", tool.slug()));
          return Some(Effect::SaveToolOutput { tool, key, filename });
        }
      },
      Action::OpenAsset => {
        if let Some(Overlay::Media { gallery, token, .. }) = &self.maybe_overlay
          && let Some(file) = self.workspace.item(*gallery, token)
          && self.workspace.asset_kind(token).is_some()
          && is_http_url(&file.full_url)
        {
          return Some(Effect::OpenUrl(file.full_url.clone()));
        }
      },
      Action::RetryModels(media) => self.workspace.retry_models(media),
      Action::RetryPrice(media) => self.workspace.retry_price(media),
      Action::GalleryOffset(gallery, index) => {
        self.workspace.gallery_mut(gallery).offset = index;
        self.maybe_gallery_focus = Some(gallery);
      },
      Action::MoreMedia(gallery, offset) => {
        self.workspace.load_more(gallery, Some(offset));
        self.maybe_gallery_focus = Some(gallery);
      },
      Action::DismissJob(gallery, token) => self.workspace.gallery_mut(gallery).store.dismiss(&token),
      Action::OpenMedia(gallery, token) => {
        if self.workspace.item(gallery, &token).is_some() {
          self.workspace.request_prompt(gallery, &token, Instant::now());
          self.open_overlay(
            Overlay::Media { gallery, token: token.clone(), confirm_delete: false },
            Action::OpenMedia(gallery, token),
          );
        }
      },
      Action::StepMedia(previous) => self.step_media(previous),
      Action::CopyPrompt => {
        if let Some(Overlay::Media { gallery, token, .. }) = &self.maybe_overlay
          && let Some(item) = self.workspace.item(*gallery, token)
          && let Some(prompt) = self.workspace.prompt(item)
        {
          self.copy(prompt.to_owned(), "Prompt copied.");
        }
      },
      Action::Download => {
        if let Some(Overlay::Media { gallery, token, .. }) = &self.maybe_overlay
          && let Some(item) = self.workspace.item(*gallery, token).filter(|item| self.workspace.can_download(item))
        {
          return Some(Effect::SaveMedia {
            gallery: *gallery,
            token: token.clone(),
            filename: if let Some(kind) = self.workspace.asset_kind(token) {
              let stem = if kind == "3D world" { "artcraft-world" } else { "artcraft-object" };
              server_tools::extension(&item.full_url).map_or_else(|| stem.to_owned(), |ext| format!("{stem}.{ext}"))
            } else {
              overlay::download_name(item)
            },
          });
        }
      },
      Action::ConfirmDelete | Action::CancelDelete => {
        if let Some(Overlay::Media { confirm_delete, .. }) = &mut self.maybe_overlay {
          *confirm_delete = action == Action::ConfirmDelete;
          self.maybe_toast = None;
          self.maybe_focus_request = Some(if *confirm_delete { Action::CancelDelete } else { Action::ConfirmDelete });
        }
      },
      Action::DeleteMedia => {
        if let Some(Overlay::Media { gallery, token, confirm_delete: true }) = &self.maybe_overlay {
          self.maybe_toast = None;
          self.workspace.delete(*gallery, token.clone(), Instant::now());
          self.maybe_focus_request = Some(Action::CancelDelete);
        }
      },
    }
    None
  }

  fn open_overlay(&mut self, overlay: Overlay, from: Action) {
    let focus = match overlay {
      Overlay::SignIn if !self.workspace.login.busy() => Action::SignInBrowser,
      _ => Action::CloseOverlay,
    };
    self.stage.cancel_gesture();
    self.maybe_overlay = Some(overlay);
    self.maybe_gallery_focus = None;
    self.maybe_return_focus = Some(from);
    self.maybe_focus_request = Some(focus);
    self.maybe_toast = None;
  }

  fn close_overlay(&mut self) {
    if matches!(self.maybe_overlay.take(), Some(Overlay::SignIn)) {
      self.password.take();
      self.username.reset(&mut self.text, "");
    }
    self.maybe_focus_request = self.maybe_return_focus.take();
  }

  fn step_media(&mut self, previous: bool) {
    let Some(Overlay::Media { gallery, token, confirm_delete: false }) = &mut self.maybe_overlay else {
      return;
    };
    let tokens = self.workspace.gallery(*gallery).store.ordered_tokens();
    let Some(index) = tokens.iter().position(|value| value == token) else {
      return;
    };
    let next = if previous { index.checked_sub(1) } else { Some(index + 1) };
    if let Some(target) = next.and_then(|i| tokens.get(i)) {
      token.clone_from(target);
      self.workspace.request_prompt(*gallery, token, Instant::now());
      self.maybe_toast = None;
      if next == Some(0) || next == Some(tokens.len() - 1) {
        self.maybe_focus_request = Some(Action::StepMedia(!previous));
      }
    }
  }

  fn copy(&mut self, text: String, message: &str) {
    match write_clipboard(text) {
      Ok(()) => self.maybe_toast = Some(Toast { text: message.into(), error: false }),
      Err(error) => self.notify_error(error),
    }
  }

  fn open_picker(&mut self, picker: Picker) {
    let Page::Create(media) = self.page else {
      return;
    };
    let model = self.workspace.model();
    let choices = model.choices(media, picker);
    if !choices.is_empty() {
      let index = model
        .draft(media)
        .selections
        .get(&picker)
        .and_then(|id| choices.iter().position(|choice| &choice.id == id))
        .unwrap_or(0);
      self.maybe_picker = Some(PickerMenu { picker, start: 0 });
      self.focus_option(index);
    }
  }

  fn close_picker(&mut self) {
    if let Some(menu) = self.maybe_picker.take() {
      self.maybe_focus_request = Some(Action::TogglePicker(menu.picker));
    }
  }

  fn open_picker_kind(&self) -> Option<Picker> {
    self.maybe_picker.map(|menu| menu.picker)
  }

  fn picker_step(&mut self, menu: PickerMenu, reverse: bool) {
    let Page::Create(media) = self.page else {
      return;
    };
    let choices = self.workspace.model().choices(media, menu.picker);
    if choices.is_empty() {
      return;
    }
    let current = self.focus.focused().and_then(|id| self.controls.action(id)).and_then(|action| match action {
      Action::Choose(picker, id) if *picker == menu.picker => choices.iter().position(|choice| &choice.id == id),
      _ => None,
    });
    let next = current.map_or(menu.start, |index| {
      if reverse {
        (index + choices.len() - 1) % choices.len()
      } else {
        (index + 1) % choices.len()
      }
    });
    self.focus_option(next);
  }

  fn focus_option(&mut self, index: usize) {
    let (Some(menu), Page::Create(media)) = (&mut self.maybe_picker, self.page) else {
      return;
    };
    if let Some(choice) = self.workspace.model().choices(media, menu.picker).get(index) {
      menu.start = index / OPTIONS_PER_PAGE * OPTIONS_PER_PAGE;
      let action = Action::Choose(menu.picker, choice.id.clone());
      if self.focus_action(&action).is_none() {
        self.maybe_focus_request = Some(action);
      }
    }
  }

  fn focus_action(&mut self, action: &Action) -> Option<NodeId> {
    let id = self.controls.id(action)?;
    self.focus.request_focus(id).then_some(id)
  }

  fn sync_stage_edit(&mut self) -> bool {
    let Some(Action::Stage(StageAction::Edit(field))) = self.focus.focused().and_then(|id| self.controls.action(id))
    else {
      return false;
    };
    if self.maybe_stage_edit.as_ref().is_some_and(|edit| edit.field == *field) {
      return false;
    }
    let Some(original) = self.stage.field_value(*field) else {
      return false;
    };
    self.stage.cancel_gesture();
    self.number.reset(&mut self.text, &original);
    self.number.select_all(&mut self.text);
    self.maybe_stage_edit = Some(StageEdit {
      field: *field,
      original,
    });
    true
  }

  fn finish_stage_edit_if_leaving(&mut self, maybe_target: Option<NodeId>) {
    if self.focus.focused() != maybe_target {
      self.finish_stage_edit();
    }
  }

  fn commit_stage_edit(&mut self) -> bool {
    let Some(edit) = self.maybe_stage_edit.as_mut() else {
      return true;
    };
    let value = self.number.text();
    if value == edit.original {
      return true;
    }
    if !self.stage.set_number(edit.field, &value) {
      return false;
    }
    edit.original = value;
    true
  }

  fn finish_stage_edit(&mut self) {
    self.commit_stage_edit();
    self.maybe_stage_edit = None;
    self.number.preedit.clear();
  }
}

fn edit_shortcut(
  editor: &mut PromptEditor,
  text: &mut TextSystem,
  input: Input,
  letter: &str,
  shift: bool,
) -> Result<bool, String> {
  Ok(match letter.to_ascii_lowercase().as_str() {
    "a" => {
      editor.select_all(text);
      false
    },
    "z" => editor.history(text, shift),
    "y" => editor.history(text, true),
    "c" | "x" => {
      let Some(selected) = editor.selected_text() else {
        return Ok(false);
      };
      write_clipboard(selected)?;
      letter.eq_ignore_ascii_case("x") && editor.edit(text, EditAction::Delete)
    },
    "v" => {
      let value = read_clipboard()?;
      let value = if matches!(input, Input::Username | Input::Stage) {
        one_line(&value)
      } else {
        value
      };
      editor.insert(text, &value)
    },
    _ => false,
  })
}

fn one_line(value: &str) -> String {
  value.chars().filter(|character| !character.is_control()).collect()
}

fn read_clipboard() -> Result<String, String> {
  arboard::Clipboard::new()
    .and_then(|mut clipboard| clipboard.get_text())
    .map_err(|error| format!("Could not paste text: {error}"))
}

fn write_clipboard(value: String) -> Result<(), String> {
  arboard::Clipboard::new()
    .and_then(|mut clipboard| clipboard.set_text(value))
    .map_err(|error| format!("Could not copy text: {error}"))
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
