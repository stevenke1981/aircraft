use std::collections::BTreeMap;

use artcraft_core::backend::Modality;
use artcraft_core::feed::types::MediaKind;

/// Stable catalog IDs and per-page draft values shared by the real and mock catalogs.
pub(crate) trait CreationViewModel {
  fn draft(&self, media: Media) -> &Draft;
  fn choices(&self, media: Media, picker: Picker) -> &[Choice];
  fn set_prompt(&mut self, media: Media, prompt: String);
  fn select(&mut self, media: Media, picker: Picker, id: &str);
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Media {
  Image,
  Video,
  Audio,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) enum Picker {
  Model,
  Aspect,
  Resolution,
  Format,
  Count,
}

#[derive(Default)]
pub(crate) struct Draft {
  pub prompt: String,
  pub selections: BTreeMap<Picker, String>,
}

pub(crate) struct Choice {
  pub id: String,
  pub label: String,
}

impl Media {
  pub const ALL: [Self; 3] = [Self::Image, Self::Video, Self::Audio];

  pub fn index(self) -> usize {
    match self {
      Self::Image => 0,
      Self::Video => 1,
      Self::Audio => 2,
    }
  }

  pub fn label(self) -> &'static str {
    match self {
      Self::Image => "Image",
      Self::Video => "Video",
      Self::Audio => "Audio",
    }
  }

  pub fn placeholder(self) -> &'static str {
    match self {
      Self::Image => "Describe what you want in the image…",
      Self::Video => "Describe what you want to happen in the video…",
      Self::Audio => "Describe a song, a sound, or a sample…",
    }
  }
}

impl From<Media> for MediaKind {
  fn from(media: Media) -> Self {
    match media {
      Media::Image => Self::Image,
      Media::Video => Self::Video,
      Media::Audio => Self::Audio,
    }
  }
}

impl From<Modality> for Media {
  fn from(modality: Modality) -> Self {
    match modality {
      Modality::Image => Self::Image,
      Modality::Video => Self::Video,
      Modality::Audio => Self::Audio,
    }
  }
}

impl Picker {
  pub fn applicable(media: Media) -> [Self; 4] {
    match media {
      Media::Image | Media::Video => [Self::Model, Self::Aspect, Self::Resolution, Self::Count],
      Media::Audio => [Self::Model, Self::Format, Self::Resolution, Self::Count],
    }
  }

  pub fn key(self) -> &'static str {
    match self {
      Self::Model => "model",
      Self::Aspect => "aspect",
      Self::Resolution => "resolution",
      Self::Format => "format",
      Self::Count => "count",
    }
  }

  pub fn label(self, media: Media) -> &'static str {
    match self {
      Self::Model => "Model",
      Self::Aspect => "Aspect ratio",
      Self::Resolution if media == Media::Audio => "Sample rate",
      Self::Resolution => "Resolution",
      Self::Format => "Format",
      Self::Count => "Count",
    }
  }
}
