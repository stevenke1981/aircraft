use std::time::{Duration, Instant};

use artcraft_stage::CameraOutput;

use super::{OutputTargets, READBACK_TIMEOUT, RenderInput, Renderer, clear_color, read_pixels};

pub(crate) struct CapturePixels {
  pub width: u32,
  pub height: u32,
  pub bytes: Vec<u8>,
  pub render: Duration,
  pub readback: Duration,
}

#[derive(Debug)]
pub(crate) enum CaptureRenderError {
  Dimensions(String),
  Device(String),
  Render(String),
  Readback(String),
}

impl Renderer {
  /// Draw only the artwork. Rendering and copy use separate submissions for timing.
  pub(in crate::stage) fn render_capture(
    &mut self,
    input: &RenderInput,
  ) -> Result<CapturePixels, CaptureRenderError> {
    CameraOutput::new(input.width, input.height)
      .map_err(|error| CaptureRenderError::Dimensions(error.to_string()))?;
    self.check_gpu().map_err(CaptureRenderError::Device)?;
    let started = Instant::now();
    let scene = self.prepare_scene(input, false).map_err(CaptureRenderError::Render)?;
    if scene.assets.issue_count != 0 {
      let detail = scene
        .assets
        .issues
        .first()
        .map_or("Check that all visible models are ready.", |issue| issue.message.as_str());
      return Err(CaptureRenderError::Render(format!(
        "Could not include {} visible model asset(s). {detail}",
        scene.assets.issue_count,
      )));
    }
    let targets = OutputTargets::new(&self.device, input.width, input.height, self.samples)
      .map_err(CaptureRenderError::Render)?;
    self.check_gpu().map_err(CaptureRenderError::Device)?;
    log::info!(
      "Stage capture target {}×{} on {} ({:?}) with {}× MSAA. Estimated color, depth, and staging storage {:.2} MiB.",
      input.width,
      input.height,
      self.adapter_info.name,
      self.adapter_info.backend,
      self.samples,
      targets.estimated_bytes(self.samples) as f64 / 1_048_576.0,
    );
    let mut drawing = self
      .device
      .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("Stage still capture") });
    self.draw_scene(
      &mut drawing,
      targets.resolve_mesh_attachment(clear_color(input.palette.background)),
      &targets.depth,
      &scene,
    );
    self.check_gpu().map_err(CaptureRenderError::Device)?;
    let submission = self.queue.submit([drawing.finish()]);
    let drawn = self
      .device
      .poll(wgpu::PollType::Wait { submission_index: Some(submission), timeout: Some(READBACK_TIMEOUT) });
    self.check_gpu().map_err(CaptureRenderError::Device)?;
    drawn.map_err(|error| CaptureRenderError::Render(format!("The capture draw did not finish. {error}")))?;
    let render = started.elapsed();

    let started = Instant::now();
    let mut copy = self
      .device
      .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("Stage still capture readback") });
    targets.copy_to_readback(&mut copy);
    let submission = self.queue.submit([copy.finish()]);
    let pixels = read_pixels(&self.device, &targets, submission);
    self.check_gpu().map_err(CaptureRenderError::Device)?;
    let bytes = pixels.map_err(CaptureRenderError::Readback)?;
    Ok(CapturePixels { width: input.width, height: input.height, bytes, render, readback: started.elapsed() })
  }
}
