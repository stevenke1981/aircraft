use std::env;
use std::ffi::OsStr;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use accesskit::{Action, Role, TreeUpdate};
use acme_core::Scene;
use acme_render_cpu::CpuRenderer;
use anyhow::{Context, Result, ensure};
use serde_json::json;

use crate::shell::Page;
use crate::theme as t;
use crate::view_model::Media;

pub(crate) struct Diagnostics {
  pub page: Page,
  pub maybe_screenshot: Option<PathBuf>,
  pub maybe_access_dump: Option<PathBuf>,
  pub screenshot_exit: bool,
  pub mock: bool,
  pub screenshot_size: (u32, u32),
  pub screenshot_scale: f32,
  pub maybe_stage_project: Option<PathBuf>,
  pub stage_camera_preview: bool,
  pub maybe_window_spec: Option<WindowSpec>,
}

#[derive(Clone, Copy)]
pub(crate) struct WindowSpec {
  pub size: (u32, u32),
  pub scale: f64,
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
    let maybe_access_dump = env::var_os("ARTCRAFT_ACCESSKIT_DUMP").map(PathBuf::from);
    let screenshot_size = match env::var_os("ARTCRAFT_SCREENSHOT_SIZE") {
      Some(value) => {
        let value = value.to_str().context("ARTCRAFT_SCREENSHOT_SIZE must be UTF-8")?;
        let (width, height) = value
          .split_once('x')
          .context("Use WIDTHxHEIGHT for ARTCRAFT_SCREENSHOT_SIZE")?;
        let width: u32 = width.parse().context("Invalid screenshot width")?;
        let height: u32 = height.parse().context("Invalid screenshot height")?;
        ensure!(
          (t::WINDOW_MIN_WIDTH as u32..=3840).contains(&width)
            && (t::WINDOW_MIN_HEIGHT as u32..=2160).contains(&height),
          "Screenshot size must be between 960x640 and 3840x2160 logical pixels"
        );
        (width, height)
      },
      None => (t::WINDOW_WIDTH as u32, t::WINDOW_HEIGHT as u32),
    };
    let screenshot_scale = match env::var_os("ARTCRAFT_SCREENSHOT_SCALE") {
      Some(value) => {
        let scale: f32 = value
          .to_str()
          .context("ARTCRAFT_SCREENSHOT_SCALE must be UTF-8")?
          .parse()
          .context("Invalid screenshot scale")?;
        ensure!((1.0..=2.0).contains(&scale), "Screenshot scale must be between 1 and 2");
        scale
      },
      None => 1.0,
    };
    let maybe_stage_project = env::var_os("ARTCRAFT_STAGE_PROJECT").map(PathBuf::from);
    ensure!(
      maybe_stage_project.is_none() || page == Page::Stage,
      "ARTCRAFT_STAGE_PROJECT requires ARTCRAFT_PAGE=stage"
    );
    let stage_window = env::var_os("ARTCRAFT_STAGE_WINDOW").as_deref() == Some(OsStr::new("1"));
    ensure!(
      !stage_window || mock && page == Page::Stage,
      "ARTCRAFT_STAGE_WINDOW requires the Stage in mock mode"
    );
    let stage_camera_preview = env::var_os("ARTCRAFT_STAGE_CAMERA_VIEW").as_deref() == Some(OsStr::new("1"));
    ensure!(
      !stage_camera_preview || mock && page == Page::Stage,
      "ARTCRAFT_STAGE_CAMERA_VIEW requires the Stage in mock mode"
    );
    let maybe_window_spec = stage_window.then_some(WindowSpec {
      size: screenshot_size,
      scale: f64::from(screenshot_scale),
    });
    Ok(Self {
      page,
      maybe_screenshot,
      maybe_access_dump,
      screenshot_exit,
      mock,
      screenshot_size,
      screenshot_scale,
      maybe_stage_project,
      stage_camera_preview,
      maybe_window_spec,
    })
  }
}

pub(crate) fn write_access(path: &Path, update: &TreeUpdate, scale: f32) -> Result<()> {
  let actions = [
    Action::Click,
    Action::Focus,
    Action::SetValue,
    Action::SetTextSelection,
    Action::Increment,
    Action::Decrement,
    Action::Expand,
    Action::Collapse,
  ];
  let nodes: Vec<_> = update
    .nodes
    .iter()
    .map(|(id, node)| {
      json!({
        "id": id.0,
        "role": format!("{:?}", node.role()),
        "name": node.label(),
        "description": node.description(),
        "value": (node.role() != Role::PasswordInput).then(|| node.value()).flatten(),
        "bounds": node.bounds().map(|r| [r.x0, r.y0, r.x1, r.y1]),
        "children": node.children().iter().map(|id| id.0).collect::<Vec<_>>(),
        "actions": actions.iter().filter(|action| node.supports_action(**action))
          .map(|action| format!("{action:?}")).collect::<Vec<_>>(),
        "disabled": node.is_disabled(),
        "selected": node.is_selected(),
        "toggled": node.toggled().map(|state| format!("{state:?}")),
        "live": node.live().map(|live| format!("{live:?}")),
      })
    })
    .collect();
  let tree = json!({
    "scale": scale,
    "root": update.tree.as_ref().map(|tree| tree.root.0),
    "focus": update.focus.0,
    "nodes": nodes,
  });
  let file = File::create(path).with_context(|| format!("create AccessKit dump {}", path.display()))?;
  let mut writer = BufWriter::new(file);
  serde_json::to_writer_pretty(&mut writer, &tree).context("write AccessKit dump")?;
  writer.flush().context("flush AccessKit dump")?;
  log::info!("Saved ArtCraft AccessKit tree to {}", path.display());
  Ok(())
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
