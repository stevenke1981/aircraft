//! Shared composer for image, video and audio creation.

use acme_layout::Length;
use acme_style::{Styled, TextAlign};
use acme_ui::{ButtonVariant, column, row, text_input};

use crate::shell::{self, Action};
use crate::theme as t;
use crate::ui::{self, Node};
use crate::view_model::{CreationViewModel, Media, Picker};

pub(crate) fn view(
  media: Media,
  model: &dyn CreationViewModel,
  maybe_open: Option<Picker>,
  width: f32,
  height: f32,
) -> Node {
  let draft = model.draft(media);
  let composer_width = (width - t::XL * 2.0).min(t::COMPOSER_WIDTH);
  let title = format!("Create {}", media.label());
  let hint = if cfg!(target_os = "macos") {
    "⌘ + Enter to generate"
  } else {
    "Ctrl + Enter to generate"
  };
  let mut toolbar = row().key("composer-tools").items_center().gap(t::SM);
  for picker in Picker::applicable(media) {
    if picker == Picker::Count {
      toolbar = toolbar.child(row().key("toolbar-space").flex_1());
    }
    let choices = model.choices(media, picker);
    let maybe_selected = draft.selections.get(&picker).and_then(|id| choices.iter().find(|choice| &choice.id == id));
    let label = maybe_selected.map_or(picker.label(media), |choice| choice.label.as_str());
    let (width, icon) = match picker {
      Picker::Model => (t::MODEL_WIDTH, "layers"),
      Picker::Aspect => (t::PICKER_WIDTH, "aspect"),
      Picker::Resolution => (t::PICKER_WIDTH, if media == Media::Audio { "music" } else { "resolution" }),
      Picker::Format => (t::PICKER_WIDTH, "format"),
      Picker::Count => (t::COUNT_WIDTH, ""),
    };
    let mut trigger = ui::control(format!("picker/{}", picker.key()), label)
      .w(Length::px(width))
      .bg(t::SUNKEN)
      .text_align(TextAlign::Left)
      .trailing_icon("down")
      .disabled(choices.is_empty());
    if !icon.is_empty() {
      trigger = trigger.leading_icon(icon);
    }
    toolbar = toolbar.child(trigger.on_click(Action::TogglePicker(picker)));
  }
  let generate = ui::control("generate", "Generate")
    .w(Length::px(t::GENERATE_WIDTH))
    .primary()
    .leading_icon("spark")
    .disabled(draft.prompt.trim().is_empty() || !draft.selections.contains_key(&Picker::Model))
    .on_click(Action::Generate);
  let editor = text_input("prompt")
    .label("Prompt")
    .description(media.placeholder())
    .placeholder(media.placeholder())
    .value(&draft.prompt)
    .h(Length::px(t::EDITOR_HEIGHT))
    .on_change(Action::EditPrompt);
  let composer = column()
    .key("composer")
    .w(Length::px(composer_width))
    .padding(t::MD)
    .gap(t::SM)
    .bg(t::CONTROLS)
    .rounded(t::CONTROL_RADIUS)
    .border(t::LINE_W, t::LINE)
    .child(
      row()
        .key("prompt-heading")
        .items_center()
        .child(ui::hud("Prompt", t::INK))
        .child(row().key("prompt-heading-space").flex_1())
        .child(ui::hud(hint, t::MUTED)),
    )
    .child(editor)
    .child(toolbar.child(generate));
  let empty = column().key("empty-state").flex_1().items_center().justify_center();
  let empty = if maybe_open.is_some() && height < t::COMPACT_PICKER_WINDOW_HEIGHT {
    empty.child(ui::hud("Offline preview · Generation is simulated", t::MUTED))
  } else {
    empty.child(shell::splash(width).child(ui::display(&title)).child(shell::preview_message()))
  };
  let mut area = column().key("create-page").flex_1().items_center().gap(t::SM).pb(t::XL).child(empty);
  if let Some(picker) = maybe_open {
    area = area.child(menu(media, model, picker, composer_width));
  }
  area.child(composer).build()
}

fn menu(media: Media, model: &dyn CreationViewModel, picker: Picker, composer_width: f32) -> Node {
  let mut options = column()
    .key("picker-options")
    .w(Length::px(t::MENU_WIDTH))
    .padding(t::SM)
    .gap(t::XS)
    .bg(t::PANEL)
    .rounded(t::CONTROL_RADIUS)
    .border(t::LINE_W, t::CONTROL_EDGE)
    .child(row().key("options-title").px(t::SM).child(ui::hud(picker.label(media), t::MUTED)));
  let maybe_selected = model.draft(media).selections.get(&picker);
  for choice in model.choices(media, picker) {
    let selected = maybe_selected == Some(&choice.id);
    let mut option = ui::control(format!("choice/{}/{}", picker.key(), choice.id), &choice.label)
      .full_width(true)
      .h(Length::px(t::NAV_HEIGHT))
      .variant(ButtonVariant::Subtle)
      .border_width(0.0)
      .text_align(TextAlign::Left)
      .selected(selected);
    if selected {
      option = option.trailing_icon("check");
    }
    options = options.child(option.on_click(Action::Choose(picker, choice.id.clone())));
  }
  let menu = row().key("picker-position").w(Length::px(composer_width));
  if picker == Picker::Count {
    menu.justify_end().pr(t::MD).child(options).build()
  } else {
    let offset = match picker {
      Picker::Model => t::MD,
      Picker::Aspect | Picker::Format => t::MD + t::MODEL_WIDTH + t::SM,
      _ => t::MD + t::MODEL_WIDTH + t::PICKER_WIDTH + t::SM * 2.0,
    };
    menu.pl(offset).child(options).build()
  }
}
