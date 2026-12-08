#![forbid(unsafe_code)]

mod app;
mod catalog;
mod diagnostics;
mod editor;
mod gallery;
mod local_media;
mod mock;
mod overlay;
mod paint;
mod prompt_box;
mod render;
mod server_tools;
mod shell;
mod stage;
mod theme;
mod ui;
mod view_model;
mod window;
mod workspace;

use std::process::ExitCode;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};

use crate::app::App;
use crate::diagnostics::Diagnostics;
use crate::workspace::Workspace;

fn main() -> ExitCode {
  env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("artcraft_acme=info")).init();
  match run() {
    Ok(()) => ExitCode::SUCCESS,
    Err(error) => {
      log::error!("{error:#}");
      ExitCode::FAILURE
    },
  }
}

fn run() -> Result<()> {
  let diagnostics = Diagnostics::from_env()?;
  if diagnostics.screenshot_exit && diagnostics.mock {
    let mut app = App::new(Workspace::mock(), diagnostics.page)?;
    if let Some(path) = diagnostics.maybe_stage_project {
      app.open_stage_project(path);
    }
    if diagnostics.stage_camera_preview {
      app.stage_preview_for_diagnostics();
    }
    let path = diagnostics.maybe_screenshot.context("missing screenshot output path")?;
    let (width, height) = diagnostics.screenshot_size;
    let scale = diagnostics.screenshot_scale;
    let started = Instant::now();
    let frame = loop {
      let frame = app.frame(width as f32, height as f32, scale)?;
      if app.screenshot_ready()? {
        break frame;
      }
      app.request_stage_frame();
      ensure!(
        started.elapsed() < Duration::from_secs(30),
        "Timed out waiting for the viewport screenshot"
      );
      thread::sleep(Duration::from_millis(8));
    };
    diagnostics::write_png(
      &path,
      physical(width, scale),
      physical(height, scale),
      scale,
      &frame.scene,
    )?;
    if let Some(path) = diagnostics.maybe_access_dump {
      diagnostics::write_access(&path, &frame.access, scale)?;
    }
    return Ok(());
  }
  window::run(diagnostics)
}

fn physical(logical: u32, scale: f32) -> u32 {
  (logical as f32 * scale).round() as u32
}
