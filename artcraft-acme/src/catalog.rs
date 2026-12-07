//! Projects the core model catalog into picker choices and OmniGen request fields.

use std::collections::BTreeMap;

use artcraft_core::backend::EnqueueMeta;
use artcraft_core::backend::providers::Provider;
use artcraft_core::models::{
  Catalog, DEFAULT_AUDIO_MODEL, DEFAULT_IMAGE_MODEL, DEFAULT_VIDEO_MODEL, ModelInfo, aspect_label, resolution_label,
  sample_rate_label,
};
use serde_json::{Map, Value, json};

use crate::view_model::{Choice, CreationViewModel, Draft, Media, Picker};

#[derive(Default)]
pub(crate) struct CatalogModel {
  core: Catalog,
  pages: [CatalogPage; 3],
}

#[derive(Default)]
struct CatalogPage {
  draft: Draft,
  choices: BTreeMap<Picker, Vec<Choice>>,
  status: CatalogStatus,
}

#[derive(Default)]
pub(crate) enum CatalogStatus {
  #[default]
  Loading,
  Ready,
  Failed(String),
}

pub(crate) struct Generation {
  pub fields: Map<String, Value>,
  pub meta: EnqueueMeta,
}

impl CatalogModel {
  pub fn core(&self) -> &Catalog {
    &self.core
  }

  pub fn status(&self, media: Media) -> &CatalogStatus {
    &self.pages[media.index()].status
  }

  pub fn loading(&mut self, media: Media) {
    self.pages[media.index()].status = CatalogStatus::Loading;
  }

  pub fn apply(&mut self, media: Media, response: Result<Vec<ModelInfo>, String>) {
    let models = match response {
      Ok(models) => models,
      Err(message) => {
        self.pages[media.index()].status = CatalogStatus::Failed(message);
        return;
      },
    };
    match media {
      Media::Image => self.core.set_image(models),
      Media::Video => self.core.set_video(models),
      Media::Audio => self.core.set_audio(models),
    }
    let models = page_models(&self.core, media);
    let page = &mut self.pages[media.index()];
    page.status = CatalogStatus::Ready;
    let choices = models
      .iter()
      .filter(|model| !model.disabled)
      .map(|model| Choice { id: model.id.clone(), label: model.name.clone() })
      .collect::<Vec<_>>();
    let current = page.draft.selections.remove(&Picker::Model);
    let default = match media {
      Media::Image => DEFAULT_IMAGE_MODEL,
      Media::Video => DEFAULT_VIDEO_MODEL,
      Media::Audio => DEFAULT_AUDIO_MODEL,
    };
    let maybe_model = current.filter(|id| choices.iter().any(|choice| choice.id == *id)).or_else(|| {
      choices
        .iter()
        .find(|choice| {
          choice.id == default
            && models.iter().any(|model| model.id == choice.id && unsupported(model, media).is_none())
        })
        .or_else(|| {
          choices
            .iter()
            .find(|choice| models.iter().any(|model| model.id == choice.id && unsupported(model, media).is_none()))
        })
        .or_else(|| choices.first())
        .map(|choice| choice.id.clone())
    });
    page.choices.insert(Picker::Model, choices);
    if let Some(id) = maybe_model {
      page.draft.selections.insert(Picker::Model, id);
    }
    self.reconcile(media);
  }

  pub fn generate_problem(&self, media: Media) -> Option<&'static str> {
    let Some(model) = self.selected(media) else {
      return Some("Choose an available model first.");
    };
    if let Some(reason) = unsupported(model, media) {
      return Some(reason);
    }
    let prompt = self.draft(media).prompt.trim();
    if prompt.is_empty() {
      Some("Add a prompt before generating.")
    } else if model.prompt_max.is_some_and(|limit| prompt.chars().count() > limit) {
      Some("Shorten the prompt to fit this model's limit.")
    } else {
      None
    }
  }

  pub fn limit(&self, media: Media) -> Option<usize> {
    self.selected(media)?.prompt_max
  }

  pub fn estimate_fields(&self, media: Media) -> Option<Map<String, Value>> {
    let model = self.selected(media)?;
    if unsupported(model, media).is_some() {
      return None;
    }
    let mut fields = self.fields(media, model);
    if media == Media::Video && model.supports_reference_mode() {
      fields.insert(
        "estimate_only".into(),
        json!({
          "total_input_video_duration_millis": 0,
          "total_input_audio_duration_millis": 0,
        }),
      );
    }
    Some(fields)
  }

  pub fn generate(&self, media: Media) -> Result<Generation, &'static str> {
    if let Some(problem) = self.generate_problem(media) {
      return Err(problem);
    }
    let model = self.selected(media).ok_or("Choose an available model first.")?;
    let draft = self.draft(media);
    let prompt = draft.prompt.trim();
    let mut fields = self.fields(media, model);
    fields.insert("prompt".into(), json!(prompt));
    if media == Media::Audio {
      let caps = &model.audio;
      for (supported, key, value) in [
        (caps.musical_key, "musical_key", json!("auto")),
        (caps.keep_lyrics, "keep_lyrics", json!(false)),
        (caps.instrumental, "is_instrumental", json!(false)),
        (caps.loopable, "is_loopable", json!(false)),
        (caps.speed, "speed", json!(1.0)),
        (caps.volume, "volume", json!(1.0)),
        (caps.pitch, "pitch", json!(0)),
      ] {
        if supported {
          fields.insert(key.into(), value);
        }
      }
    }
    let meta = EnqueueMeta {
      prompt: prompt.to_owned(),
      model_id: model.id.clone(),
      batch_count: u32::from(batch_count(media, draft, model)),
      ref_image: None,
      provider: Provider::Artcraft,
    };
    Ok(Generation { fields, meta })
  }

  fn reconcile(&mut self, media: Media) {
    let model_id = self.draft(media).selections.get(&Picker::Model);
    let maybe_model = page_models(&self.core, media).iter().find(|model| Some(&model.id) == model_id);
    let page = &mut self.pages[media.index()];
    for picker in Picker::applicable(media).into_iter().filter(|&picker| picker != Picker::Model) {
      let (choices, maybe_default) =
        maybe_model.map_or_else(|| (Vec::new(), None), |model| options(model, media, picker));
      let maybe_current = page.draft.selections.remove(&picker);
      let picked = maybe_current
        .filter(|id| choices.iter().any(|choice| &choice.id == id))
        .or_else(|| maybe_default.filter(|id| choices.iter().any(|choice| &choice.id == id)))
        .or_else(|| choices.first().map(|choice| choice.id.clone()));
      if let Some(id) = picked {
        page.draft.selections.insert(picker, id);
      }
      page.choices.insert(picker, choices);
    }
  }

  fn selected(&self, media: Media) -> Option<&ModelInfo> {
    let picked = self.draft(media).selections.get(&Picker::Model)?;
    page_models(&self.core, media).iter().find(|model| &model.id == picked && !model.disabled)
  }

  fn fields(&self, media: Media, model: &ModelInfo) -> Map<String, Value> {
    let draft = self.draft(media);
    let mut fields = Map::from_iter([("model".into(), json!(model.id))]);
    if media == Media::Audio {
      if let Some(rate) = draft.selections.get(&Picker::Resolution).and_then(|value| value.parse::<u32>().ok()) {
        fields.insert("sample_rate_hz".into(), json!(rate));
      }
      return fields;
    }
    if let Some(aspect) = ModelInfo::resolve(
      draft.selections.get(&Picker::Aspect).map(String::as_str),
      &model.aspect_ratios,
      model.aspect_default.as_ref(),
    ) {
      fields.insert("aspect_ratio".into(), json!(aspect));
    }
    if let Some(resolution) = draft.selections.get(&Picker::Resolution) {
      fields.insert("resolution".into(), json!(resolution));
    }
    if media == Media::Image
      && let Some(quality) = ModelInfo::resolve(None, &model.qualities, model.quality_default.as_ref())
        .filter(|_| !model.qualities.is_empty())
    {
      fields.insert("quality".into(), json!(quality));
    }
    let count = batch_count(media, draft, model);
    if media == Media::Image {
      fields.insert("image_batch_count".into(), json!(count));
    } else {
      if !model.batch_sizes.is_empty() {
        fields.insert("video_batch_count".into(), json!(count));
      }
      if let Some(duration) = model.resolve_duration(None, false) {
        fields.insert("duration_seconds".into(), json!(duration));
      }
      if model.sound_toggle {
        fields.insert("generate_audio".into(), json!(true));
      }
      if let Some(bitrate) = ModelInfo::resolve(None, &model.bitrates, model.bitrate_default.as_ref())
        .filter(|_| !model.bitrates.is_empty())
      {
        fields.insert("bitrate".into(), json!(bitrate));
      }
      if let Some(format) = ModelInfo::resolve(None, &model.output_formats, model.output_format_default.as_ref())
        .filter(|_| !model.output_formats.is_empty())
      {
        fields.insert("output_format".into(), json!(format));
      }
    }
    fields
  }
}

impl CreationViewModel for CatalogModel {
  fn draft(&self, media: Media) -> &Draft {
    &self.pages[media.index()].draft
  }

  fn choices(&self, media: Media, picker: Picker) -> &[Choice] {
    self.pages[media.index()].choices.get(&picker).map_or(&[], Vec::as_slice)
  }

  fn set_prompt(&mut self, media: Media, prompt: String) {
    self.pages[media.index()].draft.prompt = prompt;
  }

  fn select(&mut self, media: Media, picker: Picker, id: &str) {
    if self.choices(media, picker).iter().any(|choice| choice.id == id) {
      self.pages[media.index()].draft.selections.insert(picker, id.to_owned());
      if picker == Picker::Model {
        self.reconcile(media);
      }
    }
  }
}

fn page_models(catalog: &Catalog, media: Media) -> &[ModelInfo] {
  match media {
    Media::Image => &catalog.image_page,
    Media::Video => &catalog.video_page,
    Media::Audio => &catalog.audio_page,
  }
}

fn unsupported(model: &ModelInfo, media: Media) -> Option<&'static str> {
  if !model.prompt_supported {
    Some("This model doesn’t accept a text prompt. Choose another model.")
  } else if media == Media::Video
    && (!model.text_to_video || (model.start_frame_required && !model.supports_reference_mode()))
  {
    Some("This model needs an input frame. Reference uploads are unavailable here.")
  } else if media == Media::Audio && model.audio.requires_audio_ref {
    Some("This model needs an audio reference. Reference uploads are unavailable here.")
  } else {
    None
  }
}

fn batch_count(media: Media, draft: &Draft, model: &ModelInfo) -> u16 {
  if media == Media::Audio {
    1
  } else {
    let count = draft
      .selections
      .get(&Picker::Count)
      .and_then(|count| count.parse().ok())
      .unwrap_or(model.batch_default);
    model.valid_batch(count)
  }
}

fn options(model: &ModelInfo, media: Media, picker: Picker) -> (Vec<Choice>, Option<String>) {
  let text_choices = |values: &[String], label: fn(&str) -> String| {
    values.iter().map(|id| Choice { id: id.clone(), label: label(id) }).collect::<Vec<_>>()
  };
  match picker {
    Picker::Aspect => (text_choices(&model.aspect_ratios, aspect_label), model.aspect_default.clone()),
    Picker::Resolution if media != Media::Audio => {
      (text_choices(&model.resolutions, resolution_label), model.resolution_default.clone())
    },
    Picker::Resolution => {
      let rates = model
        .audio
        .sample_rates
        .iter()
        .map(|&rate| Choice { id: rate.to_string(), label: sample_rate_label(rate) })
        .collect();
      (rates, model.audio.sample_rate_default.map(|rate| rate.to_string()))
    },
    Picker::Count if media != Media::Audio => {
      let counts = model
        .batch_options()
        .into_iter()
        .map(|count| Choice { id: count.to_string(), label: format!("×{count}") })
        .collect();
      (counts, Some(model.batch_default.to_string()))
    },
    _ => (Vec::new(), None),
  }
}
