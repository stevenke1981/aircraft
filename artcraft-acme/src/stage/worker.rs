use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, sync_channel};
use std::thread;
use std::time::Instant;

use artcraft_stage::viewport::Projection;

use super::gpu::{Pixels, RenderInput, Renderer};

pub(super) struct Worker {
  jobs: SyncSender<Job>,
  results: Receiver<Completed>,
}

pub(super) struct Job {
  pub stamp: Stamp,
  pub input: RenderInput,
}

#[derive(Clone, Copy)]
pub(super) struct Stamp {
  pub projection: Projection,
  pub revision: u64,
  pub scene: u64,
  pub sent: Instant,
}

pub(super) struct Completed {
  pub stamp: Stamp,
  pub pixels: Result<Pixels, String>,
}

impl Worker {
  pub fn start() -> Result<Self, String> {
    let (jobs, pending) = sync_channel::<Job>(1);
    let (finished, results) = sync_channel(1);
    thread::Builder::new()
      .name("artcraft-stage-render".into())
      .spawn(move || render_frames(pending, finished))
      .map_err(|error| format!("Could not start the viewport worker. {error}"))?;
    Ok(Self { jobs, results })
  }

  pub fn submit(&self, job: Job) -> Result<(), String> {
    self
      .jobs
      .try_send(job)
      .map_err(|error| format!("The viewport worker could not accept a frame. {error}"))
  }

  pub fn try_receive(&self) -> Result<Option<Completed>, String> {
    match self.results.try_recv() {
      Ok(frame) => Ok(Some(frame)),
      Err(TryRecvError::Empty) => Ok(None),
      Err(TryRecvError::Disconnected) => Err("The viewport worker stopped. Retry to start it again.".into()),
    }
  }
}

fn render_frames(pending: Receiver<Job>, finished: SyncSender<Completed>) {
  let mut maybe_renderer = None;
  while let Ok(job) = pending.recv() {
    let pixels = match &mut maybe_renderer {
      Some(renderer) => Renderer::render(renderer, &job.input),
      None => Renderer::new().and_then(|mut renderer| {
        let pixels = renderer.render(&job.input)?;
        maybe_renderer = Some(renderer);
        Ok(pixels)
      }),
    };
    let failed = pixels.is_err();
    if finished
      .send(Completed {
        stamp: job.stamp,
        pixels,
      })
      .is_err()
      || failed
    {
      break;
    }
  }
}
