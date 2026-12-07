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
mod theme;
mod ui;
mod view_model;
mod window;
mod workspace;

use std::process::ExitCode;

use anyhow::{Context, Result};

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
    let path = diagnostics.maybe_screenshot.context("missing screenshot output path")?;
    let frame = app.frame(theme::WINDOW_WIDTH, theme::WINDOW_HEIGHT, 1.0)?;
    return diagnostics::write_png(&path, theme::WINDOW_WIDTH as u32, theme::WINDOW_HEIGHT as u32, 1.0, &frame.scene);
  }
  window::run(diagnostics)
}
