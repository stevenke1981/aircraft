//! Local frame extraction and a linear video timeline. FFmpeg runs off the UI thread.

mod ffmpeg;
mod view;

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use acme_core::{ImageKey, Rgba8Image};

use self::ffmpeg::{Frame, Piece};
use crate::ui::Node;

const POLL: Duration = Duration::from_millis(32);
const PLAY_FRAME_MS: u64 = 200;
const MAX_PIECES: usize = 32;
const MAX_SHOTS: u16 = 24;
const MIN_INTERVAL_MILLIS: u64 = 20;
const MAX_INTERVAL_MILLIS: u64 = 10_000;
const MAX_HISTORY: usize = 32;
const FIRST_TEXTURE: u64 = 1 << 59;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Mode {
  Frames,
  Editor,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum LocalAction {
  Browse,
  Play,
  Seek(u64),
  Scrub { millis: u64, duration: u64 },
  Step(i64),
  Extract,
  SaveFrame,
  Export,
  Select(usize),
  SelectFrame(usize),
  MarkIn,
  MarkOut,
  Split,
  MoveEarlier,
  MoveLater,
  Remove,
  Undo,
  Redo,
  Count(i16),
  Interval(i32),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum Dialog {
  Pick(Mode),
  Save(Mode),
}

pub(crate) struct LocalMedia {
  tools: [Tool; 2],
  tx: Sender<Event>,
  rx: Receiver<Event>,
  sequence: u64,
  next_texture: u64,
}

struct Tool {
  clips: Timeline,
  undo: Vec<Timeline>,
  redo: Vec<Timeline>,
  preview: Preview,
  shots: Vec<view::Shot>,
  selected_shot: usize,
  count: u16,
  interval: u64,
  maybe_play: Option<Playback>,
  maybe_busy: Option<u64>,
  note: Option<String>,
}

#[derive(Clone, Default)]
struct Timeline {
  pieces: Vec<Piece>,
  selected: usize,
  head: u64,
}

struct Playback {
  base: u64,
  started: Instant,
}

#[derive(Default)]
struct Preview {
  image: Option<Rgba8Image>,
  pending: Option<u64>,
  last: Option<Position>,
  failed: bool,
}

#[derive(Clone, PartialEq, Eq)]
struct Position {
  path: PathBuf,
  millis: u64,
}

enum Event {
  Open(Mode, u64, Result<Vec<Piece>, String>),
  Preview(Mode, u64, Position, Result<Frame, String>),
  Extract(u64, Result<Vec<(u64, Frame)>, String>),
  Saved(Mode, u64, Result<String, String>),
  WorkerFailed(u64, String),
}

impl LocalMedia {
  pub fn new() -> Self {
    let (tx, rx) = mpsc::channel();
    Self { tools: [Tool::new(), Tool::new()], tx, rx, sequence: 0, next_texture: FIRST_TEXTURE }
  }

  pub fn frame(&mut self, active: Option<Mode>, now: Instant) {
    while let Ok(event) = self.rx.try_recv() {
      self.apply(event);
    }
    for mode in [Mode::Frames, Mode::Editor] {
      let tool = &mut self.tools[mode.index()];
      if active == Some(mode) {
        tool.advance(now);
      } else {
        tool.maybe_play = None;
      }
    }
    if let Some(mode) = active {
      self.request_preview(mode);
    }
  }

  pub fn deadline(&self, now: Instant) -> Option<Instant> {
    (self.still_working() || self.tools.iter().any(|tool| tool.maybe_play.is_some())).then_some(now + POLL)
  }

  pub fn still_working(&self) -> bool {
    self.tools.iter().any(|tool| tool.maybe_busy.is_some() || tool.preview.pending.is_some())
  }

  pub fn view(&self, mode: Mode, width: f32, height: f32) -> Node {
    let tool = &self.tools[mode.index()];
    let name = tool
      .clips
      .pieces
      .get(tool.clips.selected)
      .map_or_else(|| "No video selected".into(), |piece| display_name(&piece.source));
    let timeline = tool
      .clips
      .pieces
      .iter()
      .map(|piece| view::Segment { name: display_name(&piece.source), millis: piece.end_ms - piece.start_ms })
      .collect();
    let mut frames = Vec::with_capacity(tool.shots.len());
    for shot in &tool.shots {
      frames.push(view::Shot { millis: shot.millis, image: shot.image.clone() });
    }
    view::view(
      mode,
      view::Panel {
        name,
        note: tool.note.clone(),
        preview: tool.preview.image.clone(),
        preview_failed: tool.preview.failed,
        elapsed: tool.clips.head,
        duration: tool.clips.duration(),
        selected: if mode == Mode::Frames { tool.selected_shot } else { tool.clips.selected },
        playing: tool.maybe_play.is_some(),
        busy: tool.maybe_busy.is_some(),
        can_save: !tool.clips.pieces.is_empty(),
        can_undo: !tool.undo.is_empty(),
        can_redo: !tool.redo.is_empty(),
        count: tool.count,
        interval: tool.interval,
        timeline,
        frames,
      },
      width,
      height,
    )
  }

  pub fn activate(&mut self, mode: Mode, action: LocalAction, now: Instant) -> Option<Dialog> {
    let tool = &mut self.tools[mode.index()];
    if tool.maybe_busy.is_some() {
      return None;
    }
    match action {
      LocalAction::Browse => {
        tool.maybe_play = None;
        return Some(Dialog::Pick(mode));
      },
      LocalAction::SaveFrame | LocalAction::Export if !tool.clips.pieces.is_empty() => {
        tool.maybe_play = None;
        return Some(Dialog::Save(mode));
      },
      LocalAction::Extract if mode == Mode::Frames => self.extract(),
      LocalAction::Play if tool.clips.duration() > 0 => {
        if tool.maybe_play.take().is_none() {
          if tool.clips.head >= tool.clips.duration() {
            tool.clips.seek(0);
          }
          tool.maybe_play = Some(Playback { base: tool.clips.head, started: now });
        }
      },
      LocalAction::Seek(value) => tool.seek(value),
      LocalAction::Step(delta) => tool.seek(tool.clips.head.saturating_add_signed(delta)),
      LocalAction::Select(index) if index < tool.clips.pieces.len() => tool.seek(tool.clips.start(index)),
      LocalAction::SelectFrame(index) if mode == Mode::Frames => {
        if let Some(shot) = tool.shots.get(index) {
          tool.selected_shot = index;
          tool.maybe_play = None;
          tool.clips.seek(shot.millis);
          tool.preview.image = Some(shot.image.clone());
        }
      },
      LocalAction::Count(delta) => tool.count = tool.count.saturating_add_signed(delta).clamp(1, MAX_SHOTS),
      LocalAction::Interval(delta) => {
        tool.interval = tool
          .interval
          .saturating_add_signed(i64::from(delta))
          .clamp(MIN_INTERVAL_MILLIS, MAX_INTERVAL_MILLIS)
      },
      LocalAction::Undo if mode == Mode::Editor => tool.undo(false),
      LocalAction::Redo if mode == Mode::Editor => tool.undo(true),
      LocalAction::MarkIn
      | LocalAction::MarkOut
      | LocalAction::Split
      | LocalAction::MoveEarlier
      | LocalAction::MoveLater
      | LocalAction::Remove
        if mode == Mode::Editor =>
      {
        tool.edit(action)
      },
      _ => {},
    }
    None
  }

  pub fn open(&mut self, mode: Mode, files: Vec<PathBuf>) {
    let tool = &self.tools[mode.index()];
    if files.is_empty() || tool.maybe_busy.is_some() {
      return;
    }
    let limit = if mode == Mode::Frames {
      1
    } else {
      MAX_PIECES.saturating_sub(tool.clips.pieces.len())
    };
    if files.len() > limit {
      self.tools[mode.index()].note = Some(if mode == Mode::Frames {
        "Choose one video.".into()
      } else {
        format!("The timeline can take {limit} more clips.")
      });
      return;
    }
    let id = self.begin(mode, "Reading video…");
    launch(&self.tx, id, move || {
      let result = files
        .into_iter()
        .map(|source| {
          let probe = ffmpeg::probe(&source).map_err(|error| format!("{} · {error}", display_name(&source)))?;
          Ok(Piece { source, start_ms: 0, end_ms: probe.duration_ms, probe })
        })
        .collect();
      Event::Open(mode, id, result)
    });
  }

  pub fn save(&mut self, mode: Mode, destination: PathBuf) {
    let tool = &self.tools[mode.index()];
    if tool.maybe_busy.is_some() {
      return;
    }
    let name = display_name(&destination);
    let id = match mode {
      Mode::Frames => {
        let Some((piece, millis, _)) = tool.clips.position() else {
          return;
        };
        let path = piece.source.clone();
        let id = self.begin(mode, "Saving source-size PNG…");
        launch(&self.tx, id, move || {
          Event::Saved(mode, id, ffmpeg::save_png(&path, millis, &destination).map(|()| name))
        });
        id
      },
      Mode::Editor => {
        let pieces = tool.clips.pieces.clone();
        if pieces.is_empty() {
          return;
        }
        let id = self.begin(mode, "Exporting video and audio…");
        launch(&self.tx, id, move || Event::Saved(mode, id, ffmpeg::export(&pieces, &destination).map(|()| name)));
        id
      },
    };
    log::debug!("Started local media save {id}");
  }

  fn extract(&mut self) {
    let mode = Mode::Frames;
    let tool = &self.tools[mode.index()];
    if tool.maybe_busy.is_some() {
      return;
    }
    let Some((piece, seed, _)) = tool.clips.position() else {
      return;
    };
    let steps = extraction_times(seed, piece.end_ms, tool.interval, tool.count);
    let path = piece.source.clone();
    let id = self.begin(mode, "Extracting frames…");
    launch(&self.tx, id, move || {
      let result = steps.into_iter().map(|ms| ffmpeg::preview_frame(&path, ms).map(|frame| (ms, frame))).collect();
      Event::Extract(id, result)
    });
  }

  fn request_preview(&mut self, mode: Mode) {
    let tool = &mut self.tools[mode.index()];
    let Some((piece, millis, _)) = tool.clips.position() else {
      return;
    };
    let millis = if tool.maybe_play.is_some() {
      (millis / PLAY_FRAME_MS * PLAY_FRAME_MS).max(piece.start_ms)
    } else {
      millis
    };
    let position = Position { path: piece.source.clone(), millis };
    if tool.preview.pending.is_some() || tool.preview.last.as_ref() == Some(&position) {
      return;
    }
    self.sequence = self.sequence.wrapping_add(1);
    let id = self.sequence;
    tool.preview.pending = Some(id);
    tool.preview.last = Some(position.clone());
    tool.preview.failed = false;
    launch(&self.tx, id, move || {
      let frame = ffmpeg::preview_frame(&position.path, position.millis);
      Event::Preview(mode, id, position, frame)
    });
  }

  fn apply(&mut self, event: Event) {
    match event {
      Event::Preview(mode, id, position, result) => {
        let tool = &mut self.tools[mode.index()];
        if tool.preview.pending != Some(id) {
          return;
        }
        tool.preview.pending = None;
        let Some((current, millis, _)) = tool.clips.position() else {
          return;
        };
        let matching = current.source == position.path && (tool.maybe_play.is_some() || millis == position.millis);
        if matching {
          match result.and_then(|frame| texture(&mut self.next_texture, frame)) {
            Ok(texture) => tool.preview.image = Some(texture),
            Err(error) => {
              tool.maybe_play = None;
              tool.preview.failed = true;
              tool.note = Some(error);
            },
          }
        } else if tool.preview.last.as_ref() == Some(&position) {
          tool.preview.last = None;
        }
      },
      Event::Open(mode, id, result) => {
        let tool = &mut self.tools[mode.index()];
        if !tool.finish(id) {
          return;
        }
        match result {
          Ok(pieces) => {
            let at = if mode == Mode::Editor {
              tool.checkpoint();
              tool.clips.duration()
            } else {
              tool.clips = Timeline::default();
              tool.shots.clear();
              tool.selected_shot = 0;
              0
            };
            tool.clips.pieces.extend(pieces);
            tool.seek(at);
            tool.invalidate_preview();
            tool.note = None;
          },
          Err(error) => tool.note = Some(error),
        }
      },
      Event::Extract(id, result) => {
        let tool = &mut self.tools[Mode::Frames.index()];
        if !tool.finish(id) {
          return;
        }
        match result.and_then(|frames| {
          frames
            .into_iter()
            .map(|(millis, frame)| texture(&mut self.next_texture, frame).map(|image| view::Shot { millis, image }))
            .collect::<Result<Vec<_>, _>>()
        }) {
          Ok(shots) => {
            tool.note = Some(format!("{} frames extracted.", shots.len()));
            tool.shots = shots;
            tool.selected_shot = 0;
            if let Some(first) = tool.shots.first() {
              tool.clips.seek(first.millis);
              tool.preview.image = Some(first.image.clone());
            }
          },
          Err(error) => tool.note = Some(error),
        }
      },
      Event::Saved(mode, id, result) => {
        let tool = &mut self.tools[mode.index()];
        if tool.finish(id) {
          tool.note = Some(result.map_or_else(|error| error, |name| format!("Saved {name}")));
        }
      },
      Event::WorkerFailed(id, error) => {
        if let Some(tool) =
          self.tools.iter_mut().find(|tool| tool.maybe_busy == Some(id) || tool.preview.pending == Some(id))
        {
          tool.finish(id);
          if tool.preview.pending == Some(id) {
            tool.preview.pending = None;
            tool.preview.failed = true;
          }
          tool.maybe_play = None;
          tool.note = Some(error);
        }
      },
    }
  }

  fn begin(&mut self, mode: Mode, message: &str) -> u64 {
    self.sequence = self.sequence.wrapping_add(1);
    let tool = &mut self.tools[mode.index()];
    tool.maybe_busy = Some(self.sequence);
    tool.maybe_play = None;
    tool.note = Some(message.to_owned());
    self.sequence
  }
}

impl Mode {
  fn index(self) -> usize {
    match self {
      Self::Frames => 0,
      Self::Editor => 1,
    }
  }
}

impl Tool {
  fn new() -> Self {
    Self {
      clips: Timeline::default(),
      undo: Vec::new(),
      redo: Vec::new(),
      preview: Preview::default(),
      shots: Vec::new(),
      selected_shot: 0,
      count: 10,
      interval: 100,
      maybe_play: None,
      maybe_busy: None,
      note: None,
    }
  }

  fn advance(&mut self, now: Instant) {
    if let Some(play) = &self.maybe_play {
      let elapsed = now.saturating_duration_since(play.started).as_millis().min(u128::from(u64::MAX)) as u64;
      self.clips.seek(play.base.saturating_add(elapsed));
      if self.clips.head >= self.clips.duration() {
        self.maybe_play = None;
      }
    }
  }

  fn seek(&mut self, value: u64) {
    self.maybe_play = None;
    self.clips.seek(value);
  }

  fn edit(&mut self, action: LocalAction) {
    let Some((piece, millis, index)) = self.clips.position() else {
      return;
    };
    let start = self.clips.start(index);
    let count = self.clips.pieces.len();
    let mut next = self.clips.clone();
    let cursor = match action {
      LocalAction::MarkIn if piece.start_ms < millis && millis < piece.end_ms => {
        next.pieces[index].start_ms = millis;
        start
      },
      LocalAction::MarkOut if piece.start_ms < millis && millis < piece.end_ms => {
        next.pieces[index].end_ms = millis;
        start + next.pieces[index].end_ms - next.pieces[index].start_ms - 1
      },
      LocalAction::Split if piece.start_ms < millis && millis < piece.end_ms && count < MAX_PIECES => {
        let mut right = piece.clone();
        right.start_ms = millis;
        next.pieces[index].end_ms = millis;
        next.pieces.insert(index + 1, right);
        next.start(index + 1)
      },
      LocalAction::MoveEarlier if index > 0 => {
        next.pieces.swap(index - 1, index);
        next.start(index - 1)
      },
      LocalAction::MoveLater if index + 1 < count => {
        next.pieces.swap(index, index + 1);
        next.start(index + 1)
      },
      LocalAction::Remove => {
        next.pieces.remove(index);
        next.start(index.min(next.pieces.len().saturating_sub(1)))
      },
      _ => return,
    };
    self.checkpoint();
    self.clips = next;
    self.seek(cursor);
    self.invalidate_preview();
    self.note = None;
  }

  fn checkpoint(&mut self) {
    if self.undo.len() >= MAX_HISTORY {
      self.undo.remove(0);
    }
    self.undo.push(self.clips.clone());
    self.redo.clear();
  }

  fn undo(&mut self, redo: bool) {
    let (earlier, later) = if redo {
      (&mut self.redo, &mut self.undo)
    } else {
      (&mut self.undo, &mut self.redo)
    };
    if let Some(replacement) = earlier.pop() {
      later.push(std::mem::replace(&mut self.clips, replacement));
      self.maybe_play = None;
      self.invalidate_preview();
      self.note = None;
    }
  }

  fn invalidate_preview(&mut self) {
    // Leave the in-flight decode marked until it replies, so scrubbing does not spawn a queue of processes.
    self.preview.image = None;
    self.preview.last = None;
    self.preview.failed = false;
  }

  fn finish(&mut self, id: u64) -> bool {
    if self.maybe_busy == Some(id) {
      self.maybe_busy = None;
      true
    } else {
      false
    }
  }
}

impl Timeline {
  fn duration(&self) -> u64 {
    self.start(self.pieces.len())
  }

  fn start(&self, index: usize) -> u64 {
    self.pieces.iter().take(index).map(|piece| piece.end_ms - piece.start_ms).sum()
  }

  fn seek(&mut self, time: u64) {
    self.head = time.min(self.duration());
    self.selected = self.position().map_or(0, |(_, _, index)| index);
  }

  fn position(&self) -> Option<(&Piece, u64, usize)> {
    let mut relative = self.head.min(self.duration().saturating_sub(1));
    for (index, piece) in self.pieces.iter().enumerate() {
      let span = piece.end_ms - piece.start_ms;
      if relative < span {
        return Some((piece, piece.start_ms + relative, index));
      }
      relative -= span;
    }
    None
  }
}

fn launch(tx: &Sender<Event>, id: u64, work: impl FnOnce() -> Event + Send + 'static) {
  let results = tx.clone();
  if let Err(error) = std::thread::Builder::new().name("artcraft-local-video".into()).spawn(move || {
    let _ = results.send(work());
  }) {
    let _ = tx.send(Event::WorkerFailed(id, format!("Could not start the video worker. {error}")));
  }
}

fn extraction_times(seed: u64, until: u64, interval: u64, count: u16) -> Vec<u64> {
  (0..u64::from(count))
    .map(|index| seed.saturating_add(index.saturating_mul(interval)))
    .take_while(|time| *time < until)
    .collect()
}

fn texture(next: &mut u64, frame: Frame) -> Result<Rgba8Image, String> {
  *next = next.wrapping_add(1);
  Rgba8Image::new(ImageKey::new(*next), 0, frame.width, frame.height, frame.rgba).map_err(|error| error.to_string())
}

fn display_name(path: &std::path::Path) -> String {
  path.file_name().map_or_else(|| "video".into(), |name| name.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests;
