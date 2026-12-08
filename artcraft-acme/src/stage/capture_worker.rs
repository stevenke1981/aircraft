//! One still-capture job. The render, pixel readback, and PNG writes run off the window thread.

use std::cell::Cell;
use std::fmt;
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, sync_channel};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use artcraft_stage::CameraOutput;
use tempfile::NamedTempFile;

use super::gpu::{CapturePixels, CaptureRenderError, RenderInput, Renderer};

const RUNNING: u8 = 0;
const CANCELLED: u8 = 1;
const SAVING: u8 = 2;
const ENCODE_ROWS: usize = 32;
const PNG_CHUNK_BYTES: usize = 64 * 1024;

pub(super) struct CaptureWorker {
  results: Receiver<Result<CapturedPng, CaptureError>>,
  control: Arc<Cancellation>,
  done: Cell<bool>,
}

#[derive(Debug)]
pub(super) struct CapturedPng {
  pub path: PathBuf,
  pub width: u32,
  pub height: u32,
  pub render: Duration,
  pub readback: Duration,
  pub encode: Duration,
}

#[derive(Debug)]
pub(super) enum CaptureError {
  Cancelled,
  Dimensions(String),
  Start(io::Error),
  Stopped,
  Device(String),
  Render(String),
  Readback(String),
  Write { path: PathBuf, detail: String },
}

#[derive(Default)]
struct Cancellation(AtomicU8);

impl CaptureWorker {
  pub fn start(input: RenderInput, path: PathBuf) -> Result<Self, CaptureError> {
    CameraOutput::new(input.width, input.height).map_err(|error| CaptureError::Dimensions(error.to_string()))?;
    Self::spawn(path, move |control| {
      let mut renderer = Renderer::new().map_err(CaptureError::Device)?;
      control.check()?;
      renderer.render_capture(&input).map_err(CaptureError::from)
    })
  }

  pub fn cancel(&self) {
    self.control.cancel();
  }

  pub fn poll(&self) -> Option<Result<CapturedPng, CaptureError>> {
    if self.done.get() {
      return None;
    }
    let result = match self.results.try_recv() {
      Ok(result) => result,
      Err(TryRecvError::Disconnected) => Err(CaptureError::Stopped),
      Err(TryRecvError::Empty) => return None,
    };
    self.done.set(true);
    Some(result)
  }

  fn spawn(
    path: PathBuf,
    render: impl FnOnce(&Cancellation) -> Result<CapturePixels, CaptureError> + Send + 'static,
  ) -> Result<Self, CaptureError> {
    let (send, results) = sync_channel(1);
    let control = Arc::new(Cancellation::default());
    let job_control = Arc::clone(&control);
    thread::Builder::new()
      .name("artcraft-stage-capture".into())
      .spawn(move || {
        let result = capture(path, &job_control, render);
        let _ = send.send(result);
      })
      .map_err(CaptureError::Start)?;
    Ok(Self { results, control, done: Cell::new(false) })
  }
}

impl Drop for CaptureWorker {
  fn drop(&mut self) {
    self.cancel();
  }
}

impl Cancellation {
  fn cancel(&self) {
    let _ = self.0.compare_exchange(RUNNING, CANCELLED, Ordering::AcqRel, Ordering::Acquire);
  }

  fn check(&self) -> Result<(), CaptureError> {
    if self.0.load(Ordering::Acquire) == CANCELLED {
      Err(CaptureError::Cancelled)
    } else {
      Ok(())
    }
  }

  fn begin_save(&self) -> Result<(), CaptureError> {
    // Cancellation wins until the final rename begins. The rename itself is atomic.
    self
      .0
      .compare_exchange(RUNNING, SAVING, Ordering::AcqRel, Ordering::Acquire)
      .map(|_| ())
      .map_err(|_| CaptureError::Cancelled)
  }
}

fn capture(
  path: PathBuf,
  control: &Cancellation,
  render: impl FnOnce(&Cancellation) -> Result<CapturePixels, CaptureError>,
) -> Result<CapturedPng, CaptureError> {
  control.check()?;
  let pixels = render(control);
  control.check()?;
  let pixels = pixels?;
  let encode = save_png(&path, &pixels, control)?;
  log::info!(
    "Stage capture completed {}×{}. Render {:.2} ms, readback {:.2} ms, PNG encode {:.2} ms.",
    pixels.width,
    pixels.height,
    pixels.render.as_secs_f64() * 1000.0,
    pixels.readback.as_secs_f64() * 1000.0,
    encode.as_secs_f64() * 1000.0,
  );
  Ok(CapturedPng {
    path,
    width: pixels.width,
    height: pixels.height,
    render: pixels.render,
    readback: pixels.readback,
    encode,
  })
}

fn save_png(path: &Path, pixels: &CapturePixels, control: &Cancellation) -> Result<Duration, CaptureError> {
  let row_bytes = pixels.width as usize * 4;
  if row_bytes == 0 || pixels.height == 0 || pixels.bytes.len() != row_bytes * pixels.height as usize {
    return Err(CaptureError::Readback("The mapped pixel data has the wrong length.".into()));
  }
  let parent = path.parent().filter(|parent| !parent.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
  let mut output = NamedTempFile::new_in(parent).map_err(|error| write_error(path, error))?;
  let started = Instant::now();
  let mut encoder = png::Encoder::new(BufWriter::new(output.as_file_mut()), pixels.width, pixels.height);
  encoder.set_color(png::ColorType::Rgba);
  encoder.set_depth(png::BitDepth::Eight);
  encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
  encoder.set_compression(png::Compression::Fast);
  encoder.set_filter(png::Filter::Sub);
  let mut writer = encoder.write_header().map_err(|error| write_error(path, error))?;
  let mut stream = writer.stream_writer_with_size(PNG_CHUNK_BYTES).map_err(|error| write_error(path, error))?;
  for part in pixels.bytes.chunks(row_bytes * ENCODE_ROWS) {
    control.check()?;
    stream.write_all(part).map_err(|error| write_error(path, error))?;
  }
  stream.finish().map_err(|error| write_error(path, error))?;
  writer.finish().map_err(|error| write_error(path, error))?;
  let encode = started.elapsed();
  control.check()?;
  output.as_file().sync_all().map_err(|error| write_error(path, error))?;
  control.begin_save()?;
  output.persist(path).map_err(|error| write_error(path, error.error))?;
  Ok(encode)
}

fn write_error(path: &Path, error: impl fmt::Display) -> CaptureError {
  CaptureError::Write { path: path.to_owned(), detail: error.to_string() }
}

impl From<CaptureRenderError> for CaptureError {
  fn from(value: CaptureRenderError) -> Self {
    match value {
      CaptureRenderError::Dimensions(error) => Self::Dimensions(error),
      CaptureRenderError::Device(error) => Self::Device(error),
      CaptureRenderError::Render(error) => Self::Render(error),
      CaptureRenderError::Readback(error) => Self::Readback(error),
    }
  }
}

impl fmt::Display for CaptureError {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Cancelled => formatter.write_str("Capture cancelled before saving."),
      Self::Dimensions(detail) => formatter.write_str(detail),
      Self::Start(error) => write!(formatter, "Could not start the capture worker. {error}"),
      Self::Stopped => formatter.write_str("The capture worker stopped. Retry capture."),
      Self::Device(detail) => {
        write!(formatter, "The graphics device could not complete the capture. {detail} Retry capture.")
      },
      Self::Render(detail) => write!(formatter, "Could not render the capture. {detail}"),
      Self::Readback(detail) => write!(formatter, "Could not read the captured pixels. {detail} Retry capture."),
      Self::Write { path, detail } => {
        write!(formatter, "Could not save the PNG to {}. {detail} Choose a writable path and retry.", path.display())
      },
    }
  }
}

impl std::error::Error for CaptureError {}

#[cfg(test)]
mod tests {
  use std::fs;

  use glam::Mat4;

  use super::*;
  use crate::stage::gpu::ViewportPalette;

  #[test]
  fn invalid_sizes_are_rejected_before_the_worker_starts() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("capture.png");
    for (width, height) in [(0, 640), (4097, 1), (4096, 2305)] {
      let input = RenderInput {
        width,
        height,
        view_projection: Mat4::IDENTITY.to_cols_array_2d(),
        eye: [0.0; 3],
        objects: Vec::new(),
        assets: Vec::new(),
        overlays: Vec::new(),
        palette: ViewportPalette { background: [0.0; 4], grid: [0.0; 4], major_grid: [0.0; 4], outline: [0.0; 4] },
      };
      assert!(matches!(CaptureWorker::start(input, path.clone()), Err(CaptureError::Dimensions(_))));
    }
    assert!(!path.exists());
  }

  #[test]
  fn device_and_mapping_errors_are_reported_and_a_new_capture_can_complete() {
    let folder = tempfile::tempdir().unwrap();
    let faults = [
      CaptureRenderError::Device("Injected graphics device loss.".into()),
      CaptureRenderError::Readback("Injected buffer mapping failure.".into()),
    ];
    for (index, fault) in faults.into_iter().enumerate() {
      let path = folder.path().join(format!("capture-{index}.png"));
      let error = CaptureError::from(fault);
      let expected = std::mem::discriminant(&error);
      let failed = CaptureWorker::spawn(path.clone(), move |_| Err(error)).unwrap();
      let error = wait(&failed).unwrap_err();
      assert_eq!(std::mem::discriminant(&error), expected);
      assert!(error.to_string().contains("Retry"));
      assert!(!path.exists());
      assert!(failed.poll().is_none());
      assert_valid_png(&path);
    }
  }

  #[test]
  fn cancelling_after_render_starts_preserves_the_destination() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("capture.png");
    fs::write(&path, b"previous file").unwrap();
    let (entered, ready) = sync_channel(1);
    let (resume, paused) = sync_channel(1);
    let worker = CaptureWorker::spawn(path.clone(), move |_| {
      entered.send(()).unwrap();
      paused.recv_timeout(Duration::from_secs(5)).unwrap();
      Ok(pixels())
    })
    .unwrap();
    ready.recv_timeout(Duration::from_secs(5)).unwrap();
    worker.cancel();
    resume.send(()).unwrap();
    assert!(matches!(wait(&worker), Err(CaptureError::Cancelled)));
    assert_eq!(fs::read(&path).unwrap(), b"previous file");
    assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
    assert_valid_png(&path);
  }

  #[test]
  fn a_failed_atomic_rename_cleans_its_temporary_png_and_can_be_retried() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("capture.png");
    fs::create_dir(&path).unwrap();
    let worker = CaptureWorker::spawn(path.clone(), |_| Ok(pixels())).unwrap();
    assert!(matches!(wait(&worker), Err(CaptureError::Write { path: failed, .. }) if failed == path));
    assert!(path.is_dir());
    assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
    fs::remove_dir(&path).unwrap();
    assert_valid_png(&path);
  }

  fn pixels() -> CapturePixels {
    CapturePixels {
      width: 19,
      height: 11,
      bytes: (0..19 * 11).flat_map(|index| [index as u8, (index / 19) as u8, 125, 255]).collect(),
      render: Duration::ZERO,
      readback: Duration::ZERO,
    }
  }

  fn assert_valid_png(path: &Path) {
    let job = CaptureWorker::spawn(path.to_owned(), |_| Ok(pixels())).unwrap();
    let saved = wait(&job).unwrap();
    let expected = pixels();
    assert_eq!(saved.path, path);
    assert_eq!((saved.width, saved.height), (expected.width, expected.height));
    let image = image::open(path).unwrap().into_rgba8();
    assert_eq!(image.dimensions(), (expected.width, expected.height));
    assert_eq!(image.into_raw(), expected.bytes);
    assert!(job.poll().is_none());
  }

  fn wait(worker: &CaptureWorker) -> Result<CapturedPng, CaptureError> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
      if let Some(result) = worker.poll() {
        return result;
      }
      assert!(Instant::now() < deadline, "Capture worker did not finish");
      thread::sleep(Duration::from_millis(1));
    }
  }
}
