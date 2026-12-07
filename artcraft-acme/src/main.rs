#![forbid(unsafe_code)]

mod app;
mod diagnostics;
mod editor;
mod mock;
mod prompt_box;
mod render;
mod shell;
mod theme;
mod ui;
mod view_model;
mod window;

use std::process::ExitCode;

use anyhow::{Context, Result};

use crate::app::App;
use crate::diagnostics::Diagnostics;
use crate::mock::MockViewModel;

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
  let mut app = App::new(Box::new(MockViewModel::new()), diagnostics.page)?;
  if diagnostics.screenshot_exit {
    let path = diagnostics.maybe_screenshot.context("missing screenshot output path")?;
    let frame = app.frame(theme::WINDOW_WIDTH, theme::WINDOW_HEIGHT, 1.0)?;
    return diagnostics::write_png(&path, theme::WINDOW_WIDTH as u32, theme::WINDOW_HEIGHT as u32, 1.0, &frame.scene);
  }
  window::run(app, diagnostics.maybe_screenshot)
}
