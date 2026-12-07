//! Projects the editor's logical lines and selection onto the AccessKit
//! text provider. Geometry comes from the laid-out runs visible in the editor.

use std::collections::BTreeMap;
use std::ops::Range;

use accesskit::{Action, Node, NodeId, Rect, Role, TextPosition, TextSelection, TreeUpdate};
use cosmic_text::{Cursor, Edit, Selection};
use unicode_segmentation::UnicodeSegmentation;

use super::PromptEditor;

const FIRST_TEXT_RUN: u64 = 1 << 62;

impl PromptEditor {
  pub fn add_text_ranges(&self, update: &mut TreeUpdate, id: NodeId) {
    let Some((_, input)) = update.nodes.iter_mut().find(|(node_id, _)| *node_id == id) else {
      return;
    };
    let cursor = self.editor.cursor();
    let anchor = match self.editor.selection() {
      Selection::Normal(anchor) => anchor,
      _ => cursor,
    };
    let nodes = self.editor.with_buffer(|buffer| {
      let mut bounds = BTreeMap::new();
      for run in buffer.layout_runs() {
        let top = self.bounds.origin.y.get() + run.line_top / self.scale;
        let bottom = top + run.line_height / self.scale;
        bounds.entry(run.line_i).and_modify(|(_, end)| *end = bottom).or_insert((top, bottom));
      }
      let x = self.bounds.origin.x.get();
      let right = x + self.bounds.size.width.get();
      let mut nodes = Vec::with_capacity(buffer.lines.len());
      let mut maybe_anchor = None;
      let mut maybe_cursor = None;
      for (line, content) in buffer.lines.iter().enumerate() {
        let value = if line + 1 < buffer.lines.len() {
          format!("{}\n", content.text())
        } else {
          content.text().to_owned()
        };
        let id = run_id(line);
        let mut run = Node::new(Role::TextRun);
        let parts = character_ranges(&value);
        let position =
          |byte| TextPosition { node: id, character_index: parts.partition_point(|range| range.end <= byte) };
        if anchor.line == line {
          maybe_anchor = Some(position(anchor.index));
        }
        if cursor.line == line {
          maybe_cursor = Some(position(cursor.index));
        }
        run.set_character_lengths(parts.iter().map(|part| part.len() as u8).collect::<Vec<_>>());
        run.set_word_lengths(word_lengths(&value, &parts));
        if let Some(&(top, bottom)) = bounds.get(&line) {
          run.set_bounds(Rect::new(x.into(), top.into(), right.into(), bottom.into()));
        }
        run.set_value(value);
        nodes.push((id, run));
      }
      if let (Some(anchor), Some(focus)) = (maybe_anchor, maybe_cursor) {
        input.set_text_selection(TextSelection { anchor, focus });
      }
      nodes
    });
    input.set_children(nodes.iter().map(|(id, _)| *id).collect::<Vec<_>>());
    input.add_action(Action::SetTextSelection);
    update.nodes.extend(nodes);
  }

  pub fn set_access_selection(&mut self, selection: &TextSelection) {
    let pair = self.editor.with_buffer(|buffer| {
      let resolve = |position: TextPosition| {
        let line = usize::try_from(position.node.0.checked_sub(FIRST_TEXT_RUN)?).ok()?;
        let text = buffer.lines.get(line)?.text();
        let parts = character_ranges(text);
        let index = position.character_index;
        if index < parts.len() {
          Some(Cursor::new(line, parts[index].start))
        } else if index == parts.len() {
          Some(Cursor::new(line, text.len()))
        } else if index == parts.len() + 1 && line + 1 < buffer.lines.len() {
          Some(Cursor::new(line + 1, 0))
        } else {
          None
        }
      };
      Some((resolve(selection.anchor)?, resolve(selection.focus)?))
    });
    if let Some((anchor, cursor)) = pair {
      self.editor.set_cursor(cursor);
      self
        .editor
        .set_selection(if anchor == cursor { Selection::None } else { Selection::Normal(anchor) });
    }
  }
}

fn run_id(line: usize) -> NodeId {
  NodeId(FIRST_TEXT_RUN + line as u64)
}

fn character_ranges(text: &str) -> Vec<Range<usize>> {
  let mut parts = Vec::new();
  for (start, grapheme) in text.grapheme_indices(true) {
    if u8::try_from(grapheme.len()).is_ok() {
      parts.push(start..start + grapheme.len());
    } else {
      // AccessKit's length array stores one byte per entry. Keep boundaries
      // valid even for a cluster with hundreds of combining code points.
      parts.extend(grapheme.char_indices().map(|(offset, ch)| start + offset..start + offset + ch.len_utf8()));
    }
  }
  parts
}

fn word_lengths(text: &str, parts: &[Range<usize>]) -> Vec<u8> {
  let mut lengths = Vec::new();
  let mut beginning = 0;
  for (start, word) in text.split_word_bound_indices() {
    let end = parts.partition_point(|part| part.end <= start + word.len());
    let count = end - beginning;
    for chunk in (0..count).step_by(usize::from(u8::MAX)) {
      lengths.push((count - chunk).min(usize::from(u8::MAX)) as u8);
    }
    beginning = end;
  }
  lengths
}
