use std::collections::BTreeMap;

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

  fn generate(&mut self, media: Media) -> Result<String, String> {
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
