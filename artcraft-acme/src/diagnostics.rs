use std::env;
use std::ffi::OsStr;
use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};

use acme_core::Scene;
use acme_render_cpu::CpuRenderer;
use anyhow::{Context, Result, ensure};

use crate::shell::Page;
use crate::view_model::Media;

pub(crate) struct Diagnostics {
  pub page: Page,
  pub maybe_screenshot: Option<PathBuf>,
  pub screenshot_exit: bool,
  pub mock: bool,
}

impl Diagnostics {
  pub fn from_env() -> Result<Self> {
    let page = match env::var_os("ARTCRAFT_PAGE") {
      Some(value) => Page::from_slug(value.to_str().context("ARTCRAFT_PAGE must be UTF-8")?)
        .with_context(|| format!("unknown ARTCRAFT_PAGE {:?}", value))?,
      None => Page::Create(Media::Image),
    };
    let maybe_screenshot = env::var_os("ARTCRAFT_SCREENSHOT").map(PathBuf::from);
    let screenshot_exit = env::var_os("ARTCRAFT_SCREENSHOT_EXIT").as_deref() == Some(OsStr::new("1"));
    ensure!(
      !screenshot_exit || maybe_screenshot.is_some(),
      "ARTCRAFT_SCREENSHOT_EXIT=1 requires ARTCRAFT_SCREENSHOT"
    );
    let mock = env::var_os("ARTCRAFT_MOCK").as_deref() == Some(OsStr::new("1"));
    Ok(Self { page, maybe_screenshot, screenshot_exit, mock })
  }
}

pub(crate) fn write_png(path: &Path, width: u32, height: u32, scale: f32, scene: &Scene) -> Result<()> {
  let mut cpu = CpuRenderer::new(width, height, scale).context("allocate screenshot renderer")?;
  cpu.render_scene(scene).context("rasterize the ArtCraft screenshot")?;
  let file = File::create(path).with_context(|| format!("create screenshot {}", path.display()))?;
  let mut encoder = png::Encoder::new(BufWriter::new(file), width, height);
  encoder.set_color(png::ColorType::Rgb);
  encoder.set_depth(png::BitDepth::Eight);
  let mut data = Vec::with_capacity(cpu.pixels().len() * 3);
  for pixel in cpu.pixels() {
    data.extend_from_slice(&pixel.to_be_bytes()[1..]);
  }
  let mut writer = encoder.write_header().context("write screenshot PNG header")?;
  writer.write_image_data(&data).context("write screenshot PNG pixels")?;
  writer.finish().context("finish screenshot PNG")?;
  log::info!("Saved ArtCraft screenshot to {}", path.display());
  Ok(())
}
