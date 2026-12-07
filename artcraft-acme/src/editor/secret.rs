//! Password editing keeps the credential out of text shaping and accessibility.

use std::ops::Range;

use acme_core::{Logical, Painter, Point, Rect};
use acme_ui::painter_bridge::theme_color;
use unicode_segmentation::UnicodeSegmentation;

use crate::theme as t;

const MAX_PASSWORD_BYTES: usize = 4096;

pub(crate) struct SecretEditor {
  value: String,
  cursor: usize,
  anchor: usize,
  bounds: Rect<Logical>,
  first_visible: usize,
}

impl SecretEditor {
  pub fn new() -> Self {
    Self { value: String::new(), cursor: 0, anchor: 0, bounds: Rect::new(0.0, 0.0, 0.0, 0.0), first_visible: 0 }
  }

  pub fn take(&mut self) -> String {
    let value = std::mem::take(&mut self.value);
    *self = Self { bounds: self.bounds, ..Self::new() };
    value
  }

  pub fn insert(&mut self, text: &str) {
    let selection = self.selection();
    let space = MAX_PASSWORD_BYTES - (self.value.len() - selection.len());
    let mut next = String::new();
    for grapheme in text.graphemes(true).filter(|grapheme| !grapheme.chars().any(char::is_control)) {
      if next.len() + grapheme.len() > space {
        break;
      }
      next.push_str(grapheme);
    }
    if !next.is_empty() {
      let cursor = selection.start + next.len();
      self.value.replace_range(selection, &next);
      // A combining mark can join the following grapheme when inserting within a string.
      self.move_to(
        self
          .value
          .grapheme_indices(true)
          .find_map(|(i, _)| (i >= cursor).then_some(i))
          .unwrap_or(self.value.len()),
        false,
      );
    }
  }

  pub fn move_by(&mut self, left: bool, extend: bool) {
    let selection = self.selection();
    let next = if !extend && !selection.is_empty() {
      if left { selection.start } else { selection.end }
    } else {
      self.neighbor(left)
    };
    self.move_to(next, extend);
  }

  pub fn move_to_end(&mut self, start: bool, extend: bool) {
    self.move_to(if start { 0 } else { self.value.len() }, extend);
  }

  pub fn select_all(&mut self) {
    self.anchor = 0;
    self.cursor = self.value.len();
  }

  pub fn delete(&mut self, backspace: bool) {
    if self.selection().is_empty() {
      self.anchor = self.neighbor(backspace);
    }
    let selection = self.selection();
    let start = selection.start;
    self.value.replace_range(selection, "");
    let boundary = self.value.grapheme_indices(true).find_map(|(i, _)| (i >= start).then_some(i));
    self.move_to(boundary.unwrap_or(self.value.len()), false);
  }

  pub fn pointer(&mut self, point: Point<Logical>, extend: bool) {
    let index = self
      .first_visible
      .saturating_add(((point.x.get() - self.bounds.origin.x.get()) / t::PASSWORD_ADVANCE).round().max(0.0) as usize);
    let next = self.value.grapheme_indices(true).nth(index).map_or(self.value.len(), |(i, _)| i);
    self.move_to(next, extend);
  }

  pub fn paint(&mut self, painter: &mut Painter<'_>, bounds: Rect<Logical>, focused: bool) {
    self.bounds = bounds;
    let capacity = (bounds.size.width.get() / t::PASSWORD_ADVANCE).floor().max(1.0) as usize;
    let cursor = self.value[..self.cursor].graphemes(true).count();
    self.first_visible = self.first_visible.min(cursor).max(cursor.saturating_sub(capacity - 1));
    let (x, y, height) = (bounds.origin.x.get(), bounds.origin.y.get(), bounds.size.height.get());
    let selection = self.selection();
    for (slot, (offset, _)) in self.value.grapheme_indices(true).skip(self.first_visible).take(capacity).enumerate() {
      let left = x + slot as f32 * t::PASSWORD_ADVANCE;
      let selected = focused && selection.contains(&offset);
      if selected {
        painter.fill_rect(Rect::new(left, y, t::PASSWORD_ADVANCE, height), theme_color(t::ACCENT));
      }
      let dot_x = left + (t::PASSWORD_ADVANCE - t::XS) * 0.5;
      painter.rounded_rect(
        Rect::new(dot_x, y + (height - t::XS) * 0.5, t::XS, t::XS),
        t::XS * 0.5,
        theme_color(if selected { t::INVERT_FG } else { t::INK }),
      );
    }
    if focused {
      let caret_x = x + (cursor - self.first_visible) as f32 * t::PASSWORD_ADVANCE;
      painter
        .fill_rect(Rect::new(caret_x, y + t::XS, t::LINE_W, (height - 2.0 * t::XS).max(1.0)), theme_color(t::WHITE));
    }
  }

  fn selection(&self) -> Range<usize> {
    self.cursor.min(self.anchor)..self.cursor.max(self.anchor)
  }

  fn neighbor(&self, left: bool) -> usize {
    if left {
      self.value[..self.cursor].grapheme_indices(true).next_back().map_or(0, |(i, _)| i)
    } else {
      self.value[self.cursor..].graphemes(true).next().map_or(self.cursor, |g| self.cursor + g.len())
    }
  }

  fn move_to(&mut self, cursor: usize, extend: bool) {
    self.cursor = cursor;
    if !extend {
      self.anchor = cursor;
    }
  }
}
