use std::collections::BTreeMap;
use std::sync::OnceLock;

use acme_core::{ImageKey, Rgba8Image};
use artcraft_core::feed::types::{FailedJob, FeedItem, MediaKind, PendingJob};

use crate::view_model::{Choice, CreationViewModel, Draft, Media, Picker};

/// Local preview catalog, with an independent draft for each creation page.
pub(crate) struct MockViewModel {
  image: MockPage,
  video: MockPage,
  audio: MockPage,
}

struct MockPage {
  draft: Draft,
  choices: BTreeMap<Picker, Vec<Choice>>,
}

const MOCK_WIDTH: u32 = 192;
const MOCK_HEIGHT: u32 = 112;
const FIRST_MOCK_IMAGE_ID: u64 = 1 << 60;
const SAMPLES: [(&str, MediaKind, &str); 8] = [
  ("evening-ridge", MediaKind::Image, "Evening Ridge"),
  ("coastline", MediaKind::Video, "Drifting Along the Coast"),
  ("rain", MediaKind::Audio, "Quiet Rain"),
  ("blue-hour", MediaKind::Image, "Blue Hour"),
  ("last-light", MediaKind::Image, "Last Light"),
  ("morning-fog", MediaKind::Video, "Morning Fog"),
  ("wind", MediaKind::Audio, "Across the Grass"),
  ("river", MediaKind::Image, "River in the Distance"),
];

pub(crate) fn library() -> Vec<FeedItem> {
  SAMPLES
    .into_iter()
    .enumerate()
    .map(|(index, (token, kind, title))| FeedItem {
      token: token.into(),
      kind,
      title: Some(title.into()),
      thumbnail: None,
      full_url: String::new(),
      created_at: -(index as i64),
      model_id: Some(
        match kind {
          MediaKind::Image => "Image Standard",
          MediaKind::Video => "Video Motion",
          MediaKind::Audio => "Audio Music",
        }
        .into(),
      ),
      prompt_token: None,
      batch_token: None,
      duration_secs: None,
      animated: None,
    })
    .collect()
}

pub(crate) fn jobs() -> (PendingJob, FailedJob) {
  let now = chrono::Utc::now().timestamp();
  let pending = PendingJob {
    job_token: "mock-pending".into(),
    kind: MediaKind::Image,
    prompt: "Evening clouds above a mountain pass".into(),
    model_id: Some("Image Standard".into()),
    created_at: now,
    server_progress: Some(36),
    expected_secs: 120.0,
    batch_count: 1,
    local: false,
  };
  let failed = FailedJob {
    job_token: "mock-failed".into(),
    prompt: "A paper lantern in the fog".into(),
    model_id: Some("Image Detail".into()),
    updated_at: now,
    reason: "Example generation failed.".into(),
    message: None,
    ref_image: None,
    local: false,
  };
  (pending, failed)
}

pub(crate) fn prompt(item: &FeedItem) -> Option<&'static str> {
  SAMPLES.iter().find(|(token, _, _)| *token == item.token).map(|(_, _, title)| *title)
}

pub(crate) fn thumbnail(item: &FeedItem) -> Option<Rgba8Image> {
  let index = SAMPLES.iter().position(|(token, _, _)| *token == item.token)?;
  static SAMPLES_RGBA: OnceLock<[Option<Rgba8Image>; SAMPLES.len()]> = OnceLock::new();
  SAMPLES_RGBA.get_or_init(|| {
    std::array::from_fn(|index| (SAMPLES[index].1 != MediaKind::Audio).then(|| landscape(index)).flatten())
  })[index]
    .clone()
}

// Original raster fixtures, drawn in code and used only in the offline preview.
fn landscape(index: usize) -> Option<Rgba8Image> {
  const SKIES: [[f32; 3]; 4] = [[53.0, 39.0, 72.0], [22.0, 70.0, 94.0], [28.0, 38.0, 60.0], [80.0, 42.0, 58.0]];
  let sky = SKIES[index % SKIES.len()];
  let mut bytes = Vec::with_capacity((MOCK_WIDTH * MOCK_HEIGHT * 4) as usize);
  for y in 0..MOCK_HEIGHT {
    let height = y as f32 / MOCK_HEIGHT as f32;
    for x in 0..MOCK_WIDTH {
      let horizontal = x as f32 / MOCK_WIDTH as f32;
      let sun = (1.0 - ((horizontal - 0.68).hypot(height - 0.34) * 2.4)).max(0.0);
      let ridge = 0.57 + 0.10 * (horizontal * 8.0 + index as f32).sin() + 0.04 * (horizontal * 31.0).cos();
      let foreground = 0.82 + 0.09 * (horizontal * 11.0).cos();
      let color = if height > foreground {
        [13.0, 22.0, 33.0]
      } else if height > ridge {
        [27.0 + 26.0 * sun, 44.0 + 13.0 * sun, 64.0 + 12.0 * sun]
      } else {
        [sky[0] + sun * 142.0, sky[1] + sun * 91.0, sky[2] + sun * 46.0]
      };
      bytes.extend(color.map(|channel| channel as u8));
      bytes.push(255);
    }
  }
  Rgba8Image::new(ImageKey::new(FIRST_MOCK_IMAGE_ID + index as u64), 0, MOCK_WIDTH, MOCK_HEIGHT, bytes).ok()
}

impl MockViewModel {
  pub fn new() -> Self {
    Self {
      image: MockPage::new(
        Media::Image,
        [
          (Picker::Model, &[("image-standard", "Image Standard"), ("image-detail", "Image Detail")]),
          (Picker::Aspect, &[("1:1", "1:1"), ("16:9", "16:9"), ("9:16", "9:16"), ("4:3", "4:3")]),
          (Picker::Resolution, &[("1k", "1K"), ("2k", "2K"), ("4k", "4K")]),
          (Picker::Count, &[("1", "×1"), ("2", "×2"), ("4", "×4")]),
        ],
      ),
      video: MockPage::new(
        Media::Video,
        [
          (Picker::Model, &[("video-motion", "Video Motion"), ("video-fast", "Video Fast")]),
          (Picker::Aspect, &[("16:9", "16:9"), ("9:16", "9:16"), ("1:1", "1:1")]),
          (Picker::Resolution, &[("720p", "720p"), ("1080p", "1080p")]),
          (Picker::Count, &[("1", "×1"), ("2", "×2")]),
        ],
      ),
      audio: MockPage::new(
        Media::Audio,
        [
          (Picker::Model, &[("audio-music", "Audio Music"), ("audio-effects", "Audio Effects")]),
          (Picker::Format, &[("wav", "WAV"), ("mp3", "MP3")]),
          (Picker::Resolution, &[("44100", "44.1 kHz"), ("48000", "48 kHz"), ("24000", "24 kHz")]),
          (Picker::Count, &[("1", "×1"), ("2", "×2")]),
        ],
      ),
    }
  }

  pub fn generate(&self, media: Media) -> Result<String, String> {
    let draft = self.draft(media);
    if draft.prompt.trim().is_empty() {
      return Err("Add a prompt before generating.".to_owned());
    }
    let settings = Picker::applicable(media)
      .into_iter()
      .filter_map(|picker| {
        let id = draft.selections.get(&picker)?;
        self
          .choices(media, picker)
          .iter()
          .find(|choice| choice.id == *id)
          .map(|choice| choice.label.as_str())
      })
      .collect::<Vec<_>>();
    Ok(format!("Simulation only. No media generated.\n{}", settings.join(" · ")))
  }

  fn page(&self, media: Media) -> &MockPage {
    match media {
      Media::Image => &self.image,
      Media::Video => &self.video,
      Media::Audio => &self.audio,
    }
  }

  fn page_mut(&mut self, media: Media) -> &mut MockPage {
    match media {
      Media::Image => &mut self.image,
      Media::Video => &mut self.video,
      Media::Audio => &mut self.audio,
    }
  }
}

impl CreationViewModel for MockViewModel {
  fn draft(&self, media: Media) -> &Draft {
    &self.page(media).draft
  }

  fn choices(&self, media: Media, picker: Picker) -> &[Choice] {
    self.page(media).choices.get(&picker).map_or(&[], Vec::as_slice)
  }

  fn set_prompt(&mut self, media: Media, prompt: String) {
    self.page_mut(media).draft.prompt = prompt;
  }

  fn select(&mut self, media: Media, picker: Picker, id: &str) {
    if self.choices(media, picker).iter().any(|choice| choice.id == id) {
      self.page_mut(media).draft.selections.insert(picker, id.to_owned());
    }
  }
}

impl MockPage {
  fn new(media: Media, entries: [(Picker, &[(&str, &str)]); 4]) -> Self {
    let choices: BTreeMap<Picker, Vec<Choice>> = entries
      .into_iter()
      .map(|(picker, values)| {
        let options = values.iter().map(|(id, label)| Choice { id: (*id).into(), label: (*label).into() }).collect();
        (picker, options)
      })
      .collect();
    let selections = Picker::applicable(media)
      .into_iter()
      .filter_map(|picker| Some((picker, choices.get(&picker)?.first()?.id.clone())))
      .collect();
    Self { draft: Draft { selections, ..Draft::default() }, choices }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn changing_one_page_keeps_other_drafts_and_rejects_foreign_options() {
    let mut mock = MockViewModel::new();
    let original = mock.draft(Media::Audio).selections.clone();
    let video_model = mock.choices(Media::Video, Picker::Model)[1].id.clone();
    mock.select(Media::Audio, Picker::Model, &video_model);
    mock.select(Media::Video, Picker::Model, &video_model);
    mock.set_prompt(Media::Video, "帆船 and moonlight".into());

    assert_eq!(mock.draft(Media::Audio).selections, original);
    assert!(mock.draft(Media::Audio).prompt.is_empty());
    assert_eq!(mock.draft(Media::Video).selections.get(&Picker::Model), Some(&video_model));
    assert!(mock.generate(Media::Audio).is_err());
    let summary = mock.generate(Media::Video).unwrap();
    assert!(summary.contains(&mock.choices(Media::Video, Picker::Model)[1].label));
    assert!(summary.contains("Simulation"));
  }
}
