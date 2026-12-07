//! Multiline prompt editing. Cosmic Text owns cursor locations and text ranges.

mod access;
pub(crate) mod secret;

use acme_core::{Logical, Painter, Point, Rect, Rgba8Image};
use anyhow::Result;
use cosmic_text::{Action, Attrs, Buffer, Change, Edit, Editor, Family, Metrics, Motion, Selection, Shaping, Wrap};

use crate::theme as t;
use crate::ui::text::{Bitmap, TextStyle, TextSystem, text_color};

const EDITOR_IMAGE: u64 = 1 << 63;
const HISTORY_LIMIT: usize = 64;

pub(crate) struct PromptEditor {
  editor: Editor<'static>,
  undo: Vec<Change>,
  redo: Vec<Change>,
  pub preedit: String,
  pub bounds: Rect<Logical>,
  scale: f32,
  image_id: u64,
  revision: u64,
  maybe_raster: Option<EditorRaster>,
}

struct EditorRaster {
  image: Rgba8Image,
  focused: bool,
}

impl PromptEditor {
  pub fn new(text: &mut TextSystem) -> Self {
    Self::with_image_id(text, EDITOR_IMAGE)
  }

  pub fn username(text: &mut TextSystem) -> Self {
    Self::with_image_id(text, EDITOR_IMAGE + 2)
  }

  pub fn number(text: &mut TextSystem) -> Self {
    Self::with_image_id(text, EDITOR_IMAGE + 4)
  }

  fn with_image_id(text: &mut TextSystem, image_id: u64) -> Self {
    let buffer = Buffer::new(&mut text.fonts, Metrics::new(t::BODY_SIZE, t::BODY_SIZE * t::LINE_HEIGHT));
    Self {
      editor: Editor::new(buffer),
      undo: Vec::new(),
      redo: Vec::new(),
      preedit: String::new(),
      bounds: Rect::new(0.0, 0.0, 0.0, 0.0),
      scale: 1.0,
      image_id,
      revision: 0,
      maybe_raster: None,
    }
  }

  pub fn reset(&mut self, text: &mut TextSystem, prompt: &str) {
    let metrics = self.editor.with_buffer(Buffer::metrics);
    let mut buffer = Buffer::new(&mut text.fonts, metrics);
    buffer.set_wrap(&mut text.fonts, Wrap::WordOrGlyph);
    buffer.set_text(&mut text.fonts, "", &Attrs::new().family(Family::Name(t::BODY_FACE)), Shaping::Advanced);
    buffer.set_size(
      &mut text.fonts,
      Some(self.bounds.size.width.get() * self.scale),
      Some(self.bounds.size.height.get() * self.scale),
    );
    self.editor = Editor::new(buffer);
    self.editor.insert_string(&normalize_lines(prompt), None);
    self.editor.shape_as_needed(&mut text.fonts, true);
    self.undo.clear();
    self.redo.clear();
    self.preedit.clear();
    self.maybe_raster = None;
  }

  pub fn paint(
    &mut self,
    painter: &mut Painter<'_>,
    text: &mut TextSystem,
    bounds: Rect<Logical>,
    focused: bool,
    scale: f32,
  ) -> Result<()> {
    self.set_bounds(text, bounds, scale);
    self.editor.shape_as_needed(&mut text.fonts, true);
    if self.maybe_raster.as_ref().is_none_or(|raster| raster.focused != focused) || self.editor.redraw() {
      let mut bitmap = Bitmap::new(bounds.size.width.get() * scale, bounds.size.height.get() * scale)?;
      self.editor.draw(
        &mut text.fonts,
        &mut text.glyphs,
        text_color(t::INK),
        text_color(if focused { t::WHITE } else { t::CLEAR }),
        text_color(t::ACCENT),
        text_color(t::INVERT_FG),
        |x, y, w, h, ink| bitmap.fill(x, y, w, h, ink),
      );
      self.revision = self.revision.wrapping_add(1);
      self.maybe_raster = Some(EditorRaster { image: bitmap.image(self.image_id, self.revision)?, focused });
      self.editor.set_redraw(false);
    }
    if let Some(raster) = &self.maybe_raster {
      painter.image(bounds, raster.image.clone());
    }
    if focused && !self.preedit.is_empty() {
      let at = self.caret();
      let clip_width = (bounds.origin.x.get() + bounds.size.width.get() - at.x.get()).max(0.0);
      let rect = Rect::new(at.x.get(), at.y.get(), clip_width, t::BODY_SIZE * t::LINE_HEIGHT);
      painter.with_clip(bounds, |painter| {
        text.paint(painter, self.image_id + 1, rect, &self.preedit, TextStyle::body(t::ACCENT_INK), scale)
      })?;
    }
    Ok(())
  }

  pub fn caret(&self) -> Point<Logical> {
    let (x, y) = self.editor.cursor_position().unwrap_or_default();
    Point::new(self.bounds.origin.x.get() + x as f32 / self.scale, self.bounds.origin.y.get() + y as f32 / self.scale)
  }

  pub fn text(&self) -> String {
    self
      .editor
      .with_buffer(|buffer| buffer.lines.iter().map(|line| line.text()).collect::<Vec<_>>().join("\n"))
  }

  pub fn pointer(&mut self, text: &mut TextSystem, at: Point<Logical>, drag: bool) {
    let x = ((at.x.get() - self.bounds.origin.x.get()) * self.scale).round() as i32;
    let y = ((at.y.get() - self.bounds.origin.y.get()) * self.scale).round() as i32;
    let action = if drag { Action::Drag { x, y } } else { Action::Click { x, y } };
    self.editor.action(&mut text.fonts, action);
  }

  pub fn scroll(&mut self, text: &mut TextSystem, lines: i32) {
    self.editor.action(&mut text.fonts, Action::Scroll { lines });
  }

  pub fn move_cursor(&mut self, text: &mut TextSystem, motion: Motion, select: bool) {
    if select && self.editor.selection() == Selection::None {
      self.editor.set_selection(Selection::Normal(self.editor.cursor()));
    } else if !select {
      self.editor.set_selection(Selection::None);
    }
    self.editor.action(&mut text.fonts, Action::Motion(motion));
  }

  pub fn select_all(&mut self, text: &mut TextSystem) {
    self.move_cursor(text, Motion::BufferStart, false);
    self.move_cursor(text, Motion::BufferEnd, true);
  }

  pub fn selected_text(&self) -> Option<String> {
    self.editor.copy_selection()
  }

  pub fn insert(&mut self, text: &mut TextSystem, value: &str) -> bool {
    if value.is_empty() {
      return false;
    }
    self.editor.start_change();
    self.editor.insert_string(&normalize_lines(value), None);
    self.finish_edit(text)
  }

  pub fn edit(&mut self, text: &mut TextSystem, action: Action) -> bool {
    self.editor.start_change();
    self.editor.action(&mut text.fonts, action);
    self.finish_edit(text)
  }

  pub fn history(&mut self, text: &mut TextSystem, redo: bool) -> bool {
    let (from, to) = if redo {
      (&mut self.redo, &mut self.undo)
    } else {
      (&mut self.undo, &mut self.redo)
    };
    let Some(mut change) = from.pop() else {
      return false;
    };
    self.editor.set_selection(Selection::None);
    let changed = self.editor.apply_change(&change);
    change.reverse();
    to.push(change);
    self.editor.shape_as_needed(&mut text.fonts, true);
    changed
  }

  fn finish_edit(&mut self, text: &mut TextSystem) -> bool {
    let Some(mut change) = self.editor.finish_change().filter(|change| !change.items.is_empty()) else {
      return false;
    };
    change.reverse();
    if self.undo.len() == HISTORY_LIMIT {
      self.undo.remove(0);
    }
    self.undo.push(change);
    self.redo.clear();
    self.editor.shape_as_needed(&mut text.fonts, true);
    true
  }

  fn set_bounds(&mut self, text: &mut TextSystem, bounds: Rect<Logical>, scale: f32) {
    if self.bounds.size != bounds.size || self.scale != scale {
      let size = t::BODY_SIZE * scale;
      self.editor.with_buffer_mut(|buffer| {
        buffer.set_metrics_and_size(
          &mut text.fonts,
          Metrics::new(size, size * t::LINE_HEIGHT),
          Some(bounds.size.width.get() * scale),
          Some(bounds.size.height.get() * scale),
        );
      });
      self.editor.shape_as_needed(&mut text.fonts, true);
      self.maybe_raster = None;
    }
    self.bounds = bounds;
    self.scale = scale;
  }
}

fn normalize_lines(text: &str) -> std::borrow::Cow<'_, str> {
  if text.contains('\r') {
    text.replace("\r\n", "\n").replace('\r', "\n").into()
  } else {
    text.into()
  }
}
