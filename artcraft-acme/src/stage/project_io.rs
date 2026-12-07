use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError, sync_channel};
use std::thread;
use std::time::Instant;

use artcraft_stage::{StageDocument, project};

pub(super) struct ProjectJob {
  result: Receiver<Result<Completed, String>>,
}

pub(super) enum Task {
  Open(PathBuf),
  Save {
    path: PathBuf,
    source: PathBuf,
    snapshot: Box<StageDocument>,
  },
}

pub(super) enum Completed {
  Open {
    path: PathBuf,
    document: Box<StageDocument>,
    started: Instant,
  },
  Save(PathBuf),
}

impl ProjectJob {
  pub fn start(task: Task) -> Result<Self, String> {
    let started = Instant::now();
    let (send, result) = sync_channel(1);
    thread::Builder::new()
      .name("artcraft-stage-project".into())
      .spawn(move || {
        let result = match task {
          Task::Open(path) => project::open(&path).map(|document| Completed::Open {
            path,
            document: Box::new(document),
            started,
          }),
          Task::Save { path, source, snapshot } => {
            project::save(&path, &snapshot, Some(&source)).map(|()| Completed::Save(path))
          },
        };
        let _ = send.send(result.map_err(|error| error.to_string()));
      })
      .map_err(|error| format!("Could not start project file work. {error}"))?;
    Ok(Self { result })
  }

  pub fn poll(&self) -> Option<Result<Completed, String>> {
    match self.result.try_recv() {
      Ok(result) => Some(result),
      Err(TryRecvError::Empty) => None,
      Err(TryRecvError::Disconnected) => Some(Err("The project file worker stopped.".into())),
    }
  }
}
