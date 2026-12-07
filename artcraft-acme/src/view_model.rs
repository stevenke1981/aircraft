use std::collections::BTreeMap;

/// UI-facing contract. A core adapter can supply the same stable IDs and draft
/// values while owning catalog refresh and generation independently of the GUI.
pub(crate) trait CreationViewModel {
  fn draft(&self, media: Media) -> &Draft;
  fn choices(&self, media: Media, picker: Picker) -> &[Choice];
  fn set_prompt(&mut self, media: Media, prompt: String);
  fn select(&mut self, media: Media, picker: Picker, id: &str);
  fn generate(&mut self, media: Media) -> Result<String, String>;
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
