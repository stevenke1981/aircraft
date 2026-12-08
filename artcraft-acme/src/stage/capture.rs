//! Local output status and the Library upload boundary.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, sync_channel};
use std::thread;

use super::capture_worker::{CaptureWorker, CapturedPng};
use super::gpu::RenderInput;

pub(super) const UPLOAD_UNAVAILABLE: &str = "Library upload unavailable";

pub(super) struct Capture {
  state: State,
  library: Arc<dyn LibraryPngUpload>,
  upload: Upload,
}

pub(super) trait LibraryPngUpload: Send + Sync + 'static {
  fn available(&self) -> bool;
  fn upload(&self, path: &Path) -> Result<String, String>;
}

pub(super) struct CaptureStatus {
  pub message: String,
  pub failed: bool,
  pub busy: bool,
  pub cancelling: bool,
  pub can_upload: bool,
  pub upload_available: bool,
}

enum State {
  Idle,
  Rendering {
    worker: CaptureWorker,
    cancelling: bool,
  },
  Failed(String),
  Saved(CapturedPng),
}

enum Upload {
  Idle,
  Pending(Receiver<Result<String, String>>),
  Uploaded,
  Failed(String),
}

struct UnavailableLibrary;

impl Capture {
  pub fn new() -> Self {
    Self { state: State::Idle, library: Arc::new(UnavailableLibrary), upload: Upload::Idle }
  }

  pub fn status(&self) -> CaptureStatus {
    let (message, failed) = match &self.state {
      State::Idle => (String::new(), false),
      State::Rendering { cancelling: true, .. } => ("Cancelling the PNG capture…".into(), false),
      State::Rendering { .. } => ("Rendering and saving the PNG…".into(), false),
      State::Failed(error) => (error.clone(), true),
      State::Saved(png) => match &self.upload {
        Upload::Idle => (format!("Saved {} × {} PNG.", png.width, png.height), false),
        Upload::Pending(_) => ("Uploading saved PNG to Library…".into(), false),
        Upload::Uploaded => ("PNG saved and uploaded to Library.".into(), false),
        Upload::Failed(error) => (error.clone(), true),
      },
    };
    CaptureStatus {
      message,
      failed,
      busy: matches!(self.state, State::Rendering { .. }),
      cancelling: matches!(self.state, State::Rendering { cancelling: true, .. }),
      can_upload: self.can_upload(),
      upload_available: self.library.available(),
    }
  }

  pub fn pending(&self) -> bool {
    matches!(self.state, State::Rendering { .. }) || matches!(self.upload, Upload::Pending(_))
  }

  pub fn can_retry(&self) -> bool {
    matches!(self.state, State::Failed(_))
  }

  pub fn start(&mut self, input: RenderInput, path: PathBuf) {
    if self.pending() {
      return;
    }
    self.upload = Upload::Idle;
    self.state = match CaptureWorker::start(input, path) {
      Ok(worker) => State::Rendering { worker, cancelling: false },
      Err(error) => State::Failed(error.to_string()),
    };
  }

  pub fn failed(&mut self, error: String) {
    if !self.pending() {
      self.state = State::Failed(error);
      self.upload = Upload::Idle;
    }
  }

  pub fn cancel(&mut self) {
    if let State::Rendering { worker, cancelling } = &mut self.state {
      worker.cancel();
      *cancelling = true;
    }
  }

  pub fn upload(&mut self) {
    let State::Saved(png) = &self.state else { return };
    if !self.can_upload() {
      return;
    }
    let path = png.path.clone();
    let source = Arc::clone(&self.library);
    let (sender, receiver) = sync_channel(1);
    self.upload = match thread::Builder::new().name("artcraft-stage-library".into()).spawn(move || {
      let _ = sender.send(source.upload(&path));
    }) {
      Ok(_) => Upload::Pending(receiver),
      Err(error) => Upload::Failed(format!("Could not start the Library upload. {error} Retry the upload.")),
    };
  }

  pub fn poll(&mut self) {
    if let State::Rendering { worker, .. } = &self.state
      && let Some(result) = worker.poll()
    {
      self.state = match result {
        Ok(png) => {
          log::info!(
            "Stage PNG saved {}x{} render_ms={:.3} readback_ms={:.3} encode_ms={:.3}",
            png.width,
            png.height,
            png.render.as_secs_f64() * 1000.0,
            png.readback.as_secs_f64() * 1000.0,
            png.encode.as_secs_f64() * 1000.0,
          );
          State::Saved(png)
        },
        Err(error) => State::Failed(error.to_string()),
      };
    }
    if let Upload::Pending(receiver) = &self.upload {
      self.upload = match receiver.try_recv() {
        Ok(Ok(_)) => Upload::Uploaded,
        Ok(Err(error)) => Upload::Failed(format!("Library upload failed. {error} Retry the upload.")),
        Err(TryRecvError::Disconnected) => Upload::Failed("The Library upload stopped. Retry the upload.".into()),
        Err(TryRecvError::Empty) => return,
      };
    }
  }

  fn can_upload(&self) -> bool {
    self.library.available()
      && matches!(self.state, State::Saved(_))
      && matches!(self.upload, Upload::Idle | Upload::Failed(_))
  }
}

impl LibraryPngUpload for UnavailableLibrary {
  fn available(&self) -> bool {
    false
  }

  fn upload(&self, _path: &Path) -> Result<String, String> {
    Err(UPLOAD_UNAVAILABLE.into())
  }
}

#[cfg(test)]
mod tests {
  use std::sync::mpsc::SyncSender;
  use std::time::{Duration, Instant};

  use super::*;

  #[test]
  fn upload_uses_only_the_local_capture_and_production_reports_unavailable() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("still.png");
    std::fs::write(&path, b"original Stage output").unwrap();
    let mut capture = Capture::new();
    capture.state = State::Saved(CapturedPng {
      path: path.clone(),
      width: 7,
      height: 9,
      render: Duration::ZERO,
      readback: Duration::ZERO,
      encode: Duration::ZERO,
    });
    capture.upload();
    assert!(!capture.pending());
    assert!(!capture.status().upload_available);

    let (uploaded, observed) = sync_channel(1);
    capture.library = Arc::new(MockLibrary(uploaded));
    assert!(capture.status().can_upload);
    capture.upload();
    assert_eq!(observed.recv_timeout(Duration::from_secs(2)).unwrap(), b"original Stage output");
    let deadline = Instant::now() + Duration::from_secs(2);
    while capture.pending() && Instant::now() < deadline {
      capture.poll();
      thread::yield_now();
    }
    assert!(matches!(capture.upload, Upload::Uploaded));
    assert!(path.is_file());
  }

  struct MockLibrary(SyncSender<Vec<u8>>);

  impl LibraryPngUpload for MockLibrary {
    fn available(&self) -> bool {
      true
    }

    fn upload(&self, path: &Path) -> Result<String, String> {
      let bytes = std::fs::read(path).map_err(|error| error.to_string())?;
      self.0.send(bytes).map_err(|error| error.to_string())?;
      Ok("test-stage-png".into())
    }
  }
}
