//! Shapes the bundled fonts for AcmeUI image primitives. This SDK revision
//! exposes system-font shaping only, so the app registers its own font bytes.

use std::collections::HashMap;

use acme_core::{ImageKey, Logical, Painter, Rect, Rgba8Image};
use acme_layout::{LayoutNode, Length};
use acme_style::{FontWeight, TextAlign};
use acme_theme::ThemeColor;
use acme_ui::{Label, LabelWrap, WidgetNode};
use anyhow::{Result, ensure};
use cosmic_text::{Attrs, Buffer, Color, Family, FontSystem, Metrics, Shaping, SwashCache, Weight, Wrap};
use unicode_segmentation::UnicodeSegmentation;

use crate::theme as t;
use crate::ui::Node;

const MAX_BITMAP_EDGE: u32 = 8192;
const MAX_LABEL_MEASUREMENTS: usize = 1024;

pub(crate) struct TextSystem {
  pub fonts: FontSystem,
  pub glyphs: SwashCache,
  labels: HashMap<u64, LabelImage>,
  measurements: HashMap<(String, u32, u16), f32>,
  frame: u64,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct TextStyle {
  pub size: f32,
  pub weight: FontWeight,
  pub ink: ThemeColor,
  pub wrap: bool,
  pub truncate: bool,
  pub align: TextAlign,
}

struct LabelImage {
  text: String,
  style: TextStyle,
  size: (f32, f32),
  scale: f32,
  maybe_image: Option<Rgba8Image>,
  seen: u64,
}

pub(crate) struct Bitmap {
  size: (u32, u32),
  pixels: Vec<u8>,
}

impl TextSystem {
  pub fn new() -> Result<Self> {
    let mut fonts = FontSystem::new();
    for (bytes, family) in t::FONTS.into_iter().zip([t::BODY_FACE, t::DISPLAY_FACE, t::MONO_FACE]) {
      let loaded = fonts.db_mut().load_font_source(cosmic_text::fontdb::Source::Binary(std::sync::Arc::new(bytes)));
      ensure!(
        loaded.iter().any(|&id| fonts
          .db()
          .face(id)
          .is_some_and(|face| { face.families.iter().any(|(name, _)| name == family) })),
        "bundled font family {family} is missing"
      );
    }
    Ok(Self { fonts, glyphs: SwashCache::new(), labels: HashMap::new(), measurements: HashMap::new(), frame: 0 })
  }

  /// Feed Acme layout the widths of its single-line labels in the actual
  /// bundled fonts. Fixed-size buttons already have both dimensions.
  pub fn size_text_nodes(&mut self, node: &Node, layout: &mut LayoutNode) {
    match node {
      WidgetNode::Label(label) if label.wrap == LabelWrap::None => {
        let style = TextStyle::label(label);
        let line_height = style.size * t::LINE_HEIGHT;
        if layout.style.width == Length::Auto && !style.truncate {
          if self.measurements.len() >= MAX_LABEL_MEASUREMENTS {
            self.measurements.clear();
          }
          let attrs = style.attrs();
          let key = (label.text.clone(), style.size.to_bits(), attrs.weight.0);
          let width = self.measurements.entry(key).or_insert_with(|| {
            let mut buffer = Buffer::new(&mut self.fonts, Metrics::new(style.size, line_height));
            buffer.set_text(&mut self.fonts, &label.text, &attrs, Shaping::Advanced);
            buffer.layout_runs().map(|run| run.line_w).fold(0.0, f32::max).ceil() + t::LINE_W
          });
          layout.style.width = Length::px(*width);
        }
        if layout.style.height == Length::Auto {
          layout.style.height = Length::px(line_height.ceil());
        }
        layout.measure = None;
      },
      WidgetNode::Button(_) if layout.style.width != Length::Auto && layout.style.height != Length::Auto => {
        layout.measure = None;
      },
      _ => {},
    }
    for (child, child_layout) in node.children().iter().zip(&mut layout.children) {
      self.size_text_nodes(child, child_layout);
    }
  }

  pub fn begin_frame(&mut self) {
    self.frame = self.frame.wrapping_add(1);
  }

  pub fn end_frame(&mut self) {
    self.labels.retain(|_, entry| entry.seen == self.frame);
  }

  pub fn paint(
    &mut self,
    painter: &mut Painter<'_>,
    key: u64,
    rect: Rect<Logical>,
    display: &str,
    style: TextStyle,
    scale: f32,
  ) -> Result<()> {
    let size = (rect.size.width.get(), rect.size.height.get());
    let entry = self
      .labels
      .get_mut(&key)
      .filter(|entry| entry.text == display && entry.style == style && entry.size == size && entry.scale == scale);
    let entry = if let Some(entry) = entry {
      entry
    } else {
      let maybe_image = self.label_image(key, display, style, size, scale)?;
      self
        .labels
        .insert(key, LabelImage { text: display.to_owned(), style, size, scale, maybe_image, seen: self.frame });
      let Some(entry) = self.labels.get_mut(&key) else {
        return Ok(());
      };
      entry
    };
    entry.seen = self.frame;
    if let Some(image) = &entry.maybe_image {
      let width = image.width() as f32 / scale;
      let height = image.height() as f32 / scale;
      let leftover = (size.0 - width).max(0.0);
      let offset = match style.align {
        TextAlign::Left => 0.0,
        TextAlign::Center => leftover / 2.0,
        TextAlign::Right => leftover,
      };
      // The bitmap already has one texel per physical pixel. A fractional origin
      // can put software-compositor sample centers on texel edges.
      let snap = |coordinate: f32| (coordinate * scale).round() / scale;
      painter.image(
        Rect::new(
          snap(rect.origin.x.get() + offset),
          snap(rect.origin.y.get() + (size.1 - height).max(0.0) / 2.0),
          width,
          height,
        ),
        image.clone(),
      );
    }
    Ok(())
  }

  fn label_image(
    &mut self,
    key: u64,
    display: &str,
    style: TextStyle,
    size: (f32, f32),
    scale: f32,
  ) -> Result<Option<Rgba8Image>> {
    if display.is_empty() || size.0 <= 0.0 || size.1 <= 0.0 {
      return Ok(None);
    }
    let metrics = Metrics::new(style.size * scale, style.size * t::LINE_HEIGHT * scale);
    let mut buffer = Buffer::new(&mut self.fonts, metrics);
    buffer.set_size(&mut self.fonts, Some(size.0 * scale), Some(size.1 * scale));
    buffer.set_wrap(&mut self.fonts, if style.wrap { Wrap::WordOrGlyph } else { Wrap::None });
    buffer.set_text(&mut self.fonts, display, &style.attrs(), Shaping::Advanced);
    if style.truncate && !style.wrap && line_width(&buffer) > size.0 * scale {
      let boundaries = display.grapheme_indices(true).map(|(i, _)| i).collect::<Vec<_>>();
      let mut left = 0;
      let mut right = boundaries.len();
      while left < right {
        let mid = left + (right - left) / 2;
        let prefix = format!("{}…", &display[..boundaries[mid]]);
        buffer.set_text(&mut self.fonts, &prefix, &style.attrs(), Shaping::Advanced);
        if line_width(&buffer) <= size.0 * scale {
          left = mid + 1;
        } else {
          right = mid;
        }
      }
      let end = boundaries.get(left.saturating_sub(1)).copied().unwrap_or_default();
      buffer.set_text(&mut self.fonts, &format!("{}…", &display[..end]), &style.attrs(), Shaping::Advanced);
    }
    let (width, height) = buffer
      .layout_runs()
      .fold((0.0_f32, 0.0_f32), |(w, h), run| (w.max(run.line_w), h.max(run.line_top + run.line_height)));
    let mut bitmap = Bitmap::new(width.min(size.0 * scale), height.min(size.1 * scale))?;
    buffer.draw(&mut self.fonts, &mut self.glyphs, text_color(style.ink), |x, y, w, h, ink| {
      bitmap.fill(x, y, w, h, ink);
    });
    Ok(Some(bitmap.image(key, self.frame)?))
  }
}

impl TextStyle {
  pub fn label(label: &Label) -> Self {
    Self {
      size: label.font_size.unwrap_or(t::BODY_SIZE),
      ink: label.color.unwrap_or(t::INK),
      weight: label.style.font_weight.unwrap_or_default(),
      wrap: label.wrap != LabelWrap::None,
      truncate: label.style.truncate.unwrap_or_default(),
      align: label.style.text_align.unwrap_or(TextAlign::Left),
    }
  }

  pub fn body(ink: ThemeColor) -> Self {
    Self {
      size: t::BODY_SIZE,
      weight: FontWeight::Normal,
      ink,
      wrap: false,
      truncate: false,
      align: TextAlign::Left,
    }
  }

  fn attrs(self) -> Attrs<'static> {
    let family = if self.size == t::HUD_SIZE {
      t::MONO_FACE
    } else if self.size >= t::DISPLAY_SIZE {
      t::DISPLAY_FACE
    } else {
      t::BODY_FACE
    };
    let weight = match self.weight {
      FontWeight::Medium => Weight::MEDIUM,
      FontWeight::SemiBold => Weight::SEMIBOLD,
      FontWeight::Bold => Weight::BOLD,
      _ => Weight::NORMAL,
    };
    Attrs::new().family(Family::Name(family)).weight(weight)
  }
}

fn line_width(buffer: &Buffer) -> f32 {
  buffer.layout_runs().map(|run| run.line_w).fold(0.0, f32::max)
}

impl Bitmap {
  pub fn new(width: f32, height: f32) -> Result<Self> {
    let size = (width.ceil().max(1.0) as u32, height.ceil().max(1.0) as u32);
    ensure!(
      size.0 <= MAX_BITMAP_EDGE && size.1 <= MAX_BITMAP_EDGE,
      "text bitmap exceeds {MAX_BITMAP_EDGE} pixels per edge"
    );
    Ok(Self { size, pixels: vec![0; size.0 as usize * size.1 as usize * 4] })
  }

  pub fn fill(&mut self, x: i32, y: i32, width: u32, height: u32, color: Color) {
    let source = color.as_rgba();
    if source[3] == 0 {
      return;
    }
    let right = (i64::from(x) + i64::from(width)).clamp(0, i64::from(self.size.0)) as usize;
    let bottom = (i64::from(y) + i64::from(height)).clamp(0, i64::from(self.size.1)) as usize;
    for row in y.max(0) as usize..bottom {
      for column in x.max(0) as usize..right {
        let offset = (row * self.size.0 as usize + column) * 4;
        blend(&mut self.pixels[offset..offset + 4], source);
      }
    }
  }

  pub fn image(self, key: u64, revision: u64) -> Result<Rgba8Image> {
    Ok(Rgba8Image::new(ImageKey::new(key), revision, self.size.0, self.size.1, self.pixels)?)
  }
}

pub(crate) fn text_color(ink: ThemeColor) -> Color {
  let to_byte = |channel: f32| (channel * 255.0).round() as u8;
  Color::rgba(to_byte(ink.red), to_byte(ink.green), to_byte(ink.blue), to_byte(ink.alpha))
}

fn blend(dst: &mut [u8], src: [u8; 4]) {
  if src[3] == 255 || dst[3] == 0 {
    dst.copy_from_slice(&src);
    return;
  }
  let front = u32::from(src[3]) * 255;
  let back = u32::from(dst[3]) * (255 - u32::from(src[3]));
  let total = front + back;
  for (dst, src) in dst[..3].iter_mut().zip(src) {
    *dst = ((u32::from(src) * front + u32::from(*dst) * back + total / 2) / total) as u8;
  }
  dst[3] = ((total + 127) / 255) as u8;
}
