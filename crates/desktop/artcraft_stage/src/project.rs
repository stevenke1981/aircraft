//! Bounded reading and atomic writing of local Stage documents.

use std::fs::{self, File};
use std::io::{self, BufWriter, Read, Write};
use std::path::Path;

use tempfile::NamedTempFile;
use thiserror::Error;

use crate::{AssetReference, NodeKind, StageDocument, StageError};

const MAX_PROJECT_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_PROJECT_NODES: usize = 2048;

#[derive(Debug, Error)]
pub enum ProjectError {
  #[error("A Stage project must be a regular file")]
  NotAFile,
  #[error("A Stage project can be at most 8 MiB")]
  TooLarge,
  #[error("A Stage project can contain at most {MAX_PROJECT_NODES} objects")]
  TooManyObjects,
  #[error("A project asset path cannot be represented as text")]
  PathEncoding,
  #[error("Could not access the Stage project. {0}")]
  Io(#[from] io::Error),
  #[error("Invalid Stage project. {0}")]
  Format(#[from] serde_json::Error),
  #[error(transparent)]
  Document(#[from] StageError),
}

pub fn open(path: &Path) -> Result<StageDocument, ProjectError> {
  let metadata = fs::metadata(path)?;
  if !metadata.is_file() {
    return Err(ProjectError::NotAFile);
  }
  if metadata.len() > MAX_PROJECT_BYTES as u64 {
    return Err(ProjectError::TooLarge);
  }
  let mut bytes = Vec::new();
  File::open(path)?
    .take((MAX_PROJECT_BYTES + 1) as u64)
    .read_to_end(&mut bytes)?;
  if bytes.len() > MAX_PROJECT_BYTES {
    return Err(ProjectError::TooLarge);
  }
  let document = serde_json::from_slice(&bytes)?;
  validate_count(&document)?;
  Ok(document)
}

/// Save a snapshot, keeping references to the same local files on Save As.
pub fn save(
  path: &Path,
  document: &StageDocument,
  maybe_source_directory: Option<&Path>,
) -> Result<(), ProjectError> {
  validate_count(document)?;
  let destination = directory(path);
  let maybe_rebased = maybe_source_directory
    .filter(|source| *source != destination)
    .map(|source| rebase(document, source))
    .transpose()?;
  let document = maybe_rebased.as_ref().unwrap_or(document);
  let mut temporary = NamedTempFile::new_in(destination)?;
  {
    let mut writer = LimitedWriter {
      writer: BufWriter::new(temporary.as_file_mut()),
      remaining: MAX_PROJECT_BYTES,
    };
    if let Err(error) = serde_json::to_writer(&mut writer, document) {
      if error.io_error_kind() == Some(io::ErrorKind::FileTooLarge) {
        return Err(ProjectError::TooLarge);
      }
      return Err(error.into());
    }
    writer.flush()?;
  }
  temporary.as_file().sync_all()?;
  temporary.persist(path).map_err(|error| error.error)?;
  Ok(())
}

pub fn directory(path: &Path) -> &Path {
  path
    .parent()
    .filter(|parent| !parent.as_os_str().is_empty())
    .unwrap_or_else(|| Path::new("."))
}

fn validate_count(document: &StageDocument) -> Result<(), ProjectError> {
  if document.nodes().len() > MAX_PROJECT_NODES {
    return Err(ProjectError::TooManyObjects);
  }
  Ok(())
}

fn rebase(document: &StageDocument, source: &Path) -> Result<StageDocument, ProjectError> {
  let source = std::path::absolute(source)?;
  let mut data = document.data().clone();
  for node in &mut data.nodes {
    if let NodeKind::Asset {
      reference: AssetReference::LocalPath(reference),
    } = &mut node.kind
      && Path::new(reference).is_relative()
    {
      *reference = source
        .join(reference.as_str())
        .to_str()
        .ok_or(ProjectError::PathEncoding)?
        .to_owned();
    }
  }
  Ok(StageDocument::from_data(data)?)
}

struct LimitedWriter<W> {
  writer: W,
  remaining: usize,
}

impl<W: Write> Write for LimitedWriter<W> {
  fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
    if buffer.len() > self.remaining {
      return Err(io::ErrorKind::FileTooLarge.into());
    }
    let written = self.writer.write(buffer)?;
    self.remaining -= written;
    Ok(written)
  }

  fn flush(&mut self) -> io::Result<()> {
    self.writer.flush()
  }
}
