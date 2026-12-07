//! Shared local document and file operations for the Draw and Edit Image pages.

mod raster;
mod view;

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use acme_core::{ImageKey, Logical, Point, Rect, Rgba8Image};
use acme_theme::ThemeColor;
use anyhow::{Result, anyhow};
use artcraft_core::backend::canvas::{CanvasKind, CanvasRequest};
use image::codecs::png::PngEncoder;
use image::imageops::{self, FilterType};
use image::{DynamicImage, ExtendedColorType, ImageDecoder, ImageEncoder, ImageReader, Limits, RgbaImage};
use tempfile::NamedTempFile;

use self::raster::{Document, PixelPoint, Region};
use self::view::{LayerInfo, Panel};
use crate::server_tools::view::JobCard;
use crate::theme as t;
use crate::ui::Node;

pub(crate) const MAX_LAYERS: usize = 6;
pub(crate) const MIN_RADIUS: u32 = 2;
pub(crate) const MAX_RADIUS: u32 = 96;
const HISTORY_SIZE: usize = 12;
const DEFAULT_SIZE: (u32, u32) = (1024, 768);
const MAX_EDGE: u32 = 1600;
const MAX_SOURCE_EDGE: u32 = 8192;
const SOURCE_MEMORY: u64 = 96 * 1024 * 1024;
const POLL: Duration = Duration::from_millis(32);
const TEXTURE: u64 = 1 << 58;

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Mode {
  Draw,
  Edit,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Brush {
  Paint,
  Erase,
  Mask,
  MaskErase,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Ink {
  Charcoal,
  White,
  Blue,
  Red,
  Gold,
  Green,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Task {
  Prompted,
  Inpaint,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum PaintAction {
  Surface,
  Browse,
  New,
  Save,
  Undo,
  Redo,
  AddLayer,
  Layer(usize),
  ToggleLayer(usize),
  ShiftLayer(i8),
  RemoveLayer,
  Brush(Brush),
  Color(Ink),
  Radius(i32),
  ClearMask,
  Submit(Task),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Dialog {
  Open,
  Save,
}

pub(crate) struct Cloud {
  pub can_submit: bool,
  pub notice: Option<&'static str>,
  pub job: Option<JobCard>,
}

pub(crate) struct Paint {
  document: Document,
  undo: Vec<Document>,
  redo: Vec<Document>,
  next_layer: u64,
  brush: Brush,
  ink: Ink,
  radius: u32,
  cursor: Option<PixelPoint>,
  stroke: Option<Stroke>,
  prompt: String,
  note: Option<String>,
  worker: Option<Receiver<Work>>,
  dirty: Option<Region>,
  preview: RgbaImage,
  texture: Rgba8Image,
}

struct Stroke {
  before: Document,
  last: Option<PixelPoint>,
  changed: bool,
}

enum Work {
  Opened(Result<Imported, String>),
  Saved(Result<String, String>),
  Prepared(Result<CanvasRequest, String>),
}

struct Imported {
  name: String,
  image: RgbaImage,
  resized: bool,
}

impl Paint {
  pub fn new() -> Result<Self> {
    let preview = RgbaImage::new(DEFAULT_SIZE.0, DEFAULT_SIZE.1);
    let texture = texture(&preview, 0)?;
    Ok(Self {
      document: Document::blank(DEFAULT_SIZE),
      undo: Vec::new(),
      redo: Vec::new(),
      next_layer: 2,
      brush: Brush::Paint,
      ink: Ink::Charcoal,
      radius: 12,
      cursor: None,
      stroke: None,
      prompt: String::new(),
      note: None,
      worker: None,
      dirty: None,
      preview,
      texture,
    })
  }

  pub fn view(&self, mode: Mode, cloud: Cloud, width: f32, height: f32) -> Node {
    let has_image = self.document.has_image();
    let has_mask = self.document.has_mask();
    let can_submit = cloud.can_submit && !self.still_working() && has_image && !self.prompt.trim().is_empty();
    let layers = self
      .document
      .layers
      .iter()
      .map(|layer| LayerInfo { name: &layer.name, visible: layer.visible })
      .collect();
    view::view(
      Panel {
        mode,
        size: self.document.size,
        image: self.texture.clone(),
        cursor: self.cursor,
        brush: self.brush,
        ink: self.ink,
        radius: self.radius,
        layers,
        active: self.document.selected,
        undo: !self.undo.is_empty(),
        redo: !self.redo.is_empty(),
        has_image,
        has_mask,
        can_prompt: can_submit,
        can_inpaint: can_submit && has_mask,
        pending: self.still_working(),
        prompt: &self.prompt,
        notice: self.note.as_deref(),
        cloud_notice: cloud.notice,
        job: cloud.job,
      },
      width,
      height,
    )
  }

  pub fn prompt(&self) -> &str {
    &self.prompt
  }

  pub fn set_prompt(&mut self, text: String) {
    self.prompt = text;
  }

  pub fn still_working(&self) -> bool {
    self.worker.is_some()
  }

  pub fn deadline(&self, now: Instant) -> Option<Instant> {
    self.still_working().then_some(now + POLL)
  }

  pub fn frame(&mut self, visible: bool) -> Option<CanvasRequest> {
    let mut request = None;
    match self.worker.as_ref().map(Receiver::try_recv) {
      Some(Ok(work)) => {
        self.worker = None;
        match work {
          Work::Opened(Ok(imported)) => self.apply_import(imported),
          Work::Saved(Ok(name)) => self.note = Some(format!("Saved {name}.")),
          Work::Prepared(Ok(prepared)) => {
            self.note = None;
            request = Some(prepared);
          },
          Work::Opened(Err(error)) | Work::Saved(Err(error)) | Work::Prepared(Err(error)) => self.note = Some(error),
        }
      },
      Some(Err(TryRecvError::Disconnected)) => {
        self.worker = None;
        self.note = Some("Canvas work ended before returning a result.".into());
      },
      _ => {},
    }
    if visible && let Err(error) = self.refresh() {
      self.note = Some(error.to_string());
    }
    request
  }

  pub fn start_pointer(&mut self, rect: Rect<Logical>, point: Point<Logical>) -> bool {
    self.begin_stroke(self.pixel_at(rect, point))
  }

  pub fn move_pointer(&mut self, rect: Rect<Logical>, point: Point<Logical>) {
    if rect.contains(point) {
      self.extend_stroke(self.pixel_at(rect, point));
    } else {
      self.pause_stroke();
    }
  }

  pub fn pause_stroke(&mut self) {
    if let Some(stroke) = &mut self.stroke {
      stroke.last = None;
    }
  }

  pub fn finish_stroke(&mut self) {
    if let Some(stroke) = self.stroke.take()
      && stroke.changed
    {
      self.remember(stroke.before);
    }
  }

  pub fn move_cursor(&mut self, dx: i32, dy: i32) {
    let (width, height) = self.document.size;
    let (x, y) = self.cursor.unwrap_or((width / 2, height / 2));
    self.cursor = Some((x.saturating_add_signed(dx).min(width - 1), y.saturating_add_signed(dy).min(height - 1)));
  }

  pub fn activate(&mut self, action: PaintAction) -> Option<Dialog> {
    self.finish_stroke();
    if self.still_working() {
      return None;
    }
    let selected = self.document.selected;
    let len = self.document.layers.len();
    match action {
      PaintAction::Browse if self.document.is_blank() || len < MAX_LAYERS => return Some(Dialog::Open),
      PaintAction::Save if self.document.has_image() => return Some(Dialog::Save),
      PaintAction::Surface => {
        let (width, height) = self.document.size;
        self.begin_stroke(self.cursor.unwrap_or((width / 2, height / 2)));
        self.finish_stroke();
      },
      PaintAction::Brush(brush) => self.brush = brush,
      PaintAction::Color(ink) => {
        self.ink = ink;
        self.brush = Brush::Paint;
      },
      PaintAction::Radius(change) => {
        self.radius = self.radius.saturating_add_signed(change).clamp(MIN_RADIUS, MAX_RADIUS)
      },
      PaintAction::Layer(index) if index < len => self.document.selected = index,
      PaintAction::Undo => self.restore(false),
      PaintAction::Redo => self.restore(true),
      PaintAction::New if !self.document.is_blank() || self.document.size != DEFAULT_SIZE => {
        self.change(|document| *document = Document::blank(DEFAULT_SIZE));
        self.note = Some("New canvas. Undo restores the previous document.".into());
      },
      PaintAction::AddLayer if len < MAX_LAYERS => {
        let name = format!("Layer {}", self.next_layer);
        self.next_layer += 1;
        self.change(|document| document.add_layer(name));
      },
      PaintAction::ToggleLayer(index) if index < len => self.change(|document| {
        document.layers[index].visible = !document.layers[index].visible;
      }),
      PaintAction::ShiftLayer(direction) => {
        if let Some(other) = selected.checked_add_signed(isize::from(direction)).filter(|index| *index < len) {
          self.change(|document| {
            document.layers.swap(selected, other);
            document.selected = other;
          });
        }
      },
      PaintAction::RemoveLayer if len > 1 => self.change(|document| {
        document.layers.remove(selected);
        document.selected = selected.min(len - 2);
      }),
      PaintAction::ClearMask if self.document.has_mask() => self.change(Document::clear_mask),
      _ => {},
    }
    None
  }

  pub fn open(&mut self, path: PathBuf) {
    if self.still_working() || (!self.document.is_blank() && self.document.layers.len() >= MAX_LAYERS) {
      return;
    }
    let target = (!self.document.is_blank()).then_some(self.document.size);
    self.launch("Opening image…", move || Work::Opened(open_image(&path, target)));
  }

  pub fn save(&mut self, path: PathBuf) {
    if self.still_working() || !self.document.has_image() {
      return;
    }
    let snapshot = self.document.clone();
    self.launch("Saving PNG…", move || Work::Saved(save_image(&path, &snapshot.composite())));
  }

  pub fn prepare(&mut self, task: Task) {
    let prompt = self.prompt.trim().to_string();
    if self.still_working()
      || prompt.is_empty()
      || !self.document.has_image()
      || (task == Task::Inpaint && !self.document.has_mask())
    {
      return;
    }
    self.finish_stroke();
    let document = self.document.clone();
    self.launch("Preparing canvas for upload…", move || Work::Prepared(prepare_request(&document, task, prompt)));
  }

  fn apply_import(&mut self, imported: Imported) {
    let blank = self.document.is_blank();
    let name = imported.name;
    let size = imported.image.dimensions();
    let resized = imported.resized;
    self.change(|document| {
      if blank {
        *document = Document::blank(size);
        document.layers.clear();
      }
      document.add_image(name.clone(), imported.image);
    });
    self.note = Some(if resized {
      format!("Opened {name} on a {} × {} canvas. Image fitted to the canvas.", size.0, size.1)
    } else {
      format!("Opened {name}.")
    });
  }

  fn launch(&mut self, note: &str, work: impl FnOnce() -> Work + Send + 'static) {
    let (tx, rx) = mpsc::channel();
    match std::thread::Builder::new().name("artcraft-canvas".into()).spawn(move || {
      let _ = tx.send(work());
    }) {
      Ok(_) => {
        self.worker = Some(rx);
        self.note = Some(note.into());
      },
      Err(error) => self.note = Some(format!("Couldn't start canvas work. {error}")),
    }
  }

  fn begin_stroke(&mut self, point: PixelPoint) -> bool {
    if self.still_working() {
      return false;
    }
    if matches!(self.brush, Brush::Paint | Brush::Erase) && !self.document.layers[self.document.selected].visible {
      self.note = Some("Show the selected layer before painting on it.".into());
      return false;
    }
    self.stroke = Some(Stroke { before: self.document.clone(), last: Some(point), changed: false });
    self.extend_stroke(point);
    true
  }

  fn extend_stroke(&mut self, point: PixelPoint) {
    let Some(stroke) = &mut self.stroke else {
      return;
    };
    self.cursor = Some(point);
    if let Some(damage) = self.document.stroke(stroke.last.unwrap_or(point), point, self.radius, self.brush, self.ink)
    {
      self.dirty = Some(self.dirty.map_or(damage, |region| region.union(damage)));
      stroke.changed = true;
    }
    stroke.last = Some(point);
  }

  fn pixel_at(&self, rect: Rect<Logical>, point: Point<Logical>) -> PixelPoint {
    let (width, height) = self.document.size;
    let x = (point.x.get() - rect.origin.x.get()) / rect.size.width.get().max(1.0);
    let y = (point.y.get() - rect.origin.y.get()) / rect.size.height.get().max(1.0);
    (((x * width as f32) as u32).min(width - 1), ((y * height as f32) as u32).min(height - 1))
  }

  fn change(&mut self, edit: impl FnOnce(&mut Document)) {
    let before = self.document.clone();
    edit(&mut self.document);
    self.remember(before);
    self.invalidate();
  }

  fn remember(&mut self, before: Document) {
    self.redo.clear();
    if self.undo.len() >= HISTORY_SIZE {
      self.undo.remove(0);
    }
    self.undo.push(before);
  }

  fn restore(&mut self, redo: bool) {
    let (from, to) = if redo {
      (&mut self.redo, &mut self.undo)
    } else {
      (&mut self.undo, &mut self.redo)
    };
    if let Some(document) = from.pop() {
      to.push(std::mem::replace(&mut self.document, document));
      self.note = None;
      self.invalidate();
    }
  }

  fn invalidate(&mut self) {
    self.dirty = Some(Region::full(self.document.size));
    self.cursor = None;
  }

  fn refresh(&mut self) -> Result<()> {
    if let Some(mut damage) = self.dirty.take() {
      let (width, height) = self.document.size;
      if self.preview.dimensions() != (width, height) {
        self.preview = RgbaImage::new(width, height);
        damage = Region::full(self.document.size);
      }
      self.document.render(&mut self.preview, damage, true);
      self.texture = texture(&self.preview, self.texture.revision().wrapping_add(1))?;
    }
    Ok(())
  }
}

impl Ink {
  pub fn token(self) -> ThemeColor {
    match self {
      Self::Charcoal => t::CHROME,
      Self::White => t::WHITE,
      Self::Blue => t::ACCENT,
      Self::Red => t::BAD,
      Self::Gold => t::CANVAS_GOLD,
      Self::Green => t::CANVAS_GREEN,
    }
  }
}

fn texture(image: &RgbaImage, revision: u64) -> Result<Rgba8Image> {
  Rgba8Image::new(ImageKey::new(TEXTURE), revision, image.width(), image.height(), image.as_raw().as_slice())
    .map_err(|error| anyhow!("Couldn't render the canvas. {error:?}"))
}

fn open_image(path: &Path, target: Option<(u32, u32)>) -> Result<Imported, String> {
  let name = filename(path);
  let mut reader = ImageReader::open(path)
    .and_then(ImageReader::with_guessed_format)
    .map_err(|error| format!("Couldn't open {name}. {error}"))?;
  let mut limits = Limits::default();
  limits.max_image_width = Some(MAX_SOURCE_EDGE);
  limits.max_image_height = Some(MAX_SOURCE_EDGE);
  limits.max_alloc = Some(SOURCE_MEMORY);
  reader.limits(limits.clone());
  let read_error = |error| format!("Couldn't read {name}. {error}");
  let mut decoder = reader.into_decoder().map_err(read_error)?;
  limits.reserve(decoder.total_bytes()).map_err(read_error)?;
  decoder.set_limits(limits).map_err(read_error)?;
  let orientation = decoder.orientation().ok();
  let mut decoded = DynamicImage::from_decoder(decoder).map_err(read_error)?;
  if let Some(orientation) = orientation {
    decoded.apply_orientation(orientation);
  }
  let source = decoded.into_rgba8();
  let original = source.dimensions();
  let limit = target.unwrap_or((MAX_EDGE, MAX_EDGE));
  let scale = (f64::from(limit.0) / f64::from(original.0))
    .min(f64::from(limit.1) / f64::from(original.1))
    .min(1.0);
  let width = (f64::from(original.0) * scale).round().max(1.0) as u32;
  let height = (f64::from(original.1) * scale).round().max(1.0) as u32;
  let resized = (width, height) != original;
  let image = if resized {
    imageops::resize(&source, width, height, FilterType::Triangle)
  } else {
    source
  };
  let image = match target.filter(|size| *size != image.dimensions()) {
    Some((canvas_w, canvas_h)) => {
      let mut canvas = RgbaImage::new(canvas_w, canvas_h);
      let (left, top) = ((canvas_w - width) / 2, (canvas_h - height) / 2);
      imageops::replace(&mut canvas, &image, i64::from(left), i64::from(top));
      canvas
    },
    None => image,
  };
  Ok(Imported { name, image, resized })
}

fn prepare_request(document: &Document, task: Task, prompt: String) -> Result<CanvasRequest, String> {
  let mut image_png = Vec::new();
  encode_png(&mut image_png, &document.composite())?;
  let kind = match task {
    Task::Prompted => CanvasKind::Prompted,
    Task::Inpaint => {
      let mut mask_png = Vec::new();
      encode_png(&mut mask_png, &document.mask_png_pixels())?;
      CanvasKind::Inpaint { mask_png }
    },
  };
  Ok(CanvasRequest { image_png, prompt, kind })
}

fn save_image(path: &Path, image: &RgbaImage) -> Result<String, String> {
  let parent = path.parent().filter(|parent| !parent.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
  let mut temporary = NamedTempFile::new_in(parent).map_err(|error| format!("Couldn't start saving PNG. {error}"))?;
  encode_png(temporary.as_file_mut(), image)?;
  temporary.persist(path).map_err(|error| format!("Couldn't save PNG. {}", error.error))?;
  Ok(filename(path))
}

fn encode_png(writer: impl std::io::Write, source: &RgbaImage) -> Result<(), String> {
  PngEncoder::new(writer)
    .write_image(source.as_raw(), source.width(), source.height(), ExtendedColorType::Rgba8)
    .map_err(|error| format!("Couldn't encode the canvas as PNG. {error}"))
}

fn filename(path: &Path) -> String {
  path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned()
}
