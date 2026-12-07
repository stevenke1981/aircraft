//! Image-space layers and the independently submitted inpaint selection.

use std::sync::Arc;

use acme_theme::ThemeColor;
use image::{GrayImage, Luma, Pixel, Rgba, RgbaImage};

use super::{Brush, Ink};
use crate::theme as t;

pub(super) type PixelPoint = (u32, u32);

#[derive(Clone)]
pub(super) struct Document {
  pub size: (u32, u32),
  pub selected: usize,
  pub layers: Vec<Layer>,
  mask: Arc<GrayImage>,
  selected_pixels: usize,
}

#[derive(Clone)]
pub(super) struct Layer {
  pub name: String,
  pub visible: bool,
  pixels: Arc<RgbaImage>,
  painted_pixels: usize,
}

#[derive(Clone, Copy)]
pub(super) struct Region {
  left: u32,
  top: u32,
  right: u32,
  bottom: u32,
}

impl Document {
  pub fn blank(size: (u32, u32)) -> Self {
    let (width, height) = size;
    Self {
      size,
      selected: 0,
      layers: vec![Layer::empty("Layer 1".into(), size)],
      mask: Arc::new(GrayImage::new(width, height)),
      selected_pixels: 0,
    }
  }

  pub fn add_image(&mut self, name: String, image: RgbaImage) {
    let painted_pixels = image.pixels().filter(|pixel| pixel[3] != 0).count();
    self.layers.push(Layer { name, visible: true, pixels: Arc::new(image), painted_pixels });
    self.selected = self.layers.len() - 1;
  }

  pub fn add_layer(&mut self, name: String) {
    self.layers.push(Layer::empty(name, self.size));
    self.selected = self.layers.len() - 1;
  }

  pub fn has_image(&self) -> bool {
    self.layers.iter().any(|layer| layer.visible && layer.painted_pixels > 0)
  }

  pub fn is_blank(&self) -> bool {
    self.layers.len() == 1 && self.layers[0].painted_pixels == 0 && !self.has_mask()
  }

  pub fn has_mask(&self) -> bool {
    self.selected_pixels > 0
  }

  pub fn clear_mask(&mut self) {
    self.mask = Arc::new(GrayImage::new(self.size.0, self.size.1));
    self.selected_pixels = 0;
  }

  pub fn mask_png_pixels(&self) -> RgbaImage {
    RgbaImage::from_fn(self.size.0, self.size.1, |x, y| {
      let marked = self.mask.get_pixel(x, y)[0];
      Rgba([255, 255, 255, marked])
    })
  }

  pub fn composite(&self) -> RgbaImage {
    let mut image = RgbaImage::new(self.size.0, self.size.1);
    self.render(&mut image, Region::full(self.size), false);
    image
  }

  pub fn render(&self, destination: &mut RgbaImage, region: Region, mask: bool) {
    let tint = rgba(t::CANVAS_MASK);
    let visible_layers: Vec<_> =
      self.layers.iter().filter(|layer| layer.visible && layer.painted_pixels > 0).collect();
    for y in region.top..region.bottom {
      for x in region.left..region.right {
        let mut pixel = Rgba([0, 0, 0, 0]);
        for layer in &visible_layers {
          let source = layer.pixels.get_pixel(x, y);
          if source[3] == 255 {
            pixel = *source;
          } else if source[3] > 0 {
            pixel.blend(source);
          }
        }
        if mask && self.mask.get_pixel(x, y)[0] != 0 {
          pixel.blend(&tint);
        }
        destination.put_pixel(x, y, pixel);
      }
    }
  }

  pub fn stroke(&mut self, from: PixelPoint, to: PixelPoint, radius: u32, brush: Brush, ink: Ink) -> Option<Region> {
    let changed = if matches!(brush, Brush::Mask | Brush::MaskErase) {
      let mark = brush == Brush::Mask;
      if !mark && !self.has_mask() {
        return None;
      }
      let mask = Arc::make_mut(&mut self.mask);
      segment(self.size, from, to, radius, |x, y| {
        let pixel = mask.get_pixel_mut(x, y);
        let old = pixel[0] > 0;
        if old == mark {
          return false;
        }
        *pixel = Luma([if mark { 255 } else { 0 }]);
        update_count(&mut self.selected_pixels, old, mark);
        true
      })
    } else {
      let layer = &mut self.layers[self.selected];
      let paint = brush == Brush::Paint;
      if !layer.visible || (!paint && layer.painted_pixels == 0) {
        return None;
      }
      let size = self.size;
      let color = if paint { rgba(ink.token()) } else { Rgba([0, 0, 0, 0]) };
      let pixels = Arc::make_mut(&mut layer.pixels);
      segment(size, from, to, radius, |x, y| {
        let pixel = pixels.get_pixel_mut(x, y);
        if *pixel == color {
          return false;
        }
        update_count(&mut layer.painted_pixels, pixel[3] > 0, paint);
        *pixel = color;
        true
      })
    };
    changed.then(|| Region::around(from, to, radius, self.size))
  }
}

impl Layer {
  fn empty(name: String, (width, height): (u32, u32)) -> Self {
    Self { name, visible: true, pixels: Arc::new(RgbaImage::new(width, height)), painted_pixels: 0 }
  }
}

impl Region {
  pub fn full((width, height): (u32, u32)) -> Self {
    Self { left: 0, top: 0, right: width, bottom: height }
  }

  pub fn union(self, other: Self) -> Self {
    Self {
      left: self.left.min(other.left),
      top: self.top.min(other.top),
      right: self.right.max(other.right),
      bottom: self.bottom.max(other.bottom),
    }
  }

  fn around(a: PixelPoint, b: PixelPoint, radius: u32, size: (u32, u32)) -> Self {
    Self {
      left: a.0.min(b.0).saturating_sub(radius),
      top: a.1.min(b.1).saturating_sub(radius),
      right: (a.0.max(b.0) + radius + 1).min(size.0),
      bottom: (a.1.max(b.1) + radius + 1).min(size.1),
    }
  }
}

fn segment(
  size: (u32, u32),
  from: PixelPoint,
  to: PixelPoint,
  radius: u32,
  mut paint: impl FnMut(u32, u32) -> bool,
) -> bool {
  let (dx, dy) = (to.0 as f32 - from.0 as f32, to.1 as f32 - from.1 as f32);
  let steps = (dx.hypot(dy) / (radius as f32 / 3.0).max(1.0)).ceil() as u32;
  let mut changed = false;
  for step in 0..=steps {
    let fraction = step as f32 / steps.max(1) as f32;
    let x = (from.0 as f32 + dx * fraction).round() as u32;
    let y = (from.1 as f32 + dy * fraction).round() as u32;
    let bounds = Region::around((x, y), (x, y), radius, size);
    let radius_squared = radius * radius;
    for row in bounds.top..bounds.bottom {
      for column in bounds.left..bounds.right {
        if x.abs_diff(column).pow(2) + y.abs_diff(row).pow(2) <= radius_squared {
          changed |= paint(column, row);
        }
      }
    }
  }
  changed
}

fn update_count(count: &mut usize, old: bool, new: bool) {
  if old != new {
    if new {
      *count += 1;
    } else {
      *count -= 1;
    }
  }
}

fn rgba(color: ThemeColor) -> Rgba<u8> {
  Rgba([color.red, color.green, color.blue, color.alpha].map(|channel| (channel * 255.0).round() as u8))
}
