//! The API backend lives in `artcraft_core`; this module re-exports it and adds what is egui's
//! own: the repaint adapter, texture upload for the media cache and the in-app video player.

pub mod video;

use std::sync::Arc;
use std::time::Duration;

use egui::{ColorImage, TextureHandle, TextureOptions};
use image::RgbaImage;

pub use artcraft_core::backend::*;
use artcraft_core::repaint::{Repaint, RepaintHandle};

/// The media cache as egui sees it: GPU textures.
pub type MediaCache = artcraft_core::backend::media_cache::MediaCache<TextureHandle>;
pub type Lookup = artcraft_core::backend::media_cache::Lookup<TextureHandle>;

/// Wakes egui from background tasks.
struct EguiRepaint(egui::Context);

impl Repaint for EguiRepaint {
  fn request_repaint(&self) {
    self.0.request_repaint();
  }

  fn request_repaint_after(&self, delay: Duration) {
    self.0.request_repaint_after(delay);
  }
}

/// The core's repaint handle for this egui context.
pub fn repaint_handle(ctx: &egui::Context) -> RepaintHandle {
  Arc::new(EguiRepaint(ctx.clone()))
}

/// Uploads the media cache's finished images as textures and evicts stale ones. Once per frame.
pub fn poll_media(cache: &mut MediaCache, ctx: &egui::Context) {
  cache.poll(|name, image| ctx.load_texture(name, to_color_image(&image), TextureOptions::LINEAR));
}

fn to_color_image(rgba: &RgbaImage) -> ColorImage {
  let size = [rgba.width() as usize, rgba.height() as usize];
  ColorImage::from_rgba_unmultiplied(size, rgba.as_raw())
}
