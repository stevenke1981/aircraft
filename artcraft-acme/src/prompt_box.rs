//! Shared composer for image, video and audio creation.

use acme_layout::Length;
use acme_style::{Styled, TextAlign};
use acme_ui::{ButtonVariant, LabelWrap, LivePoliteness, column, label_builder, row, text_input};

use crate::catalog::CatalogStatus;
use crate::gallery;
use crate::shell::Action;
use crate::theme as t;
use crate::ui::{self, Node};
use crate::view_model::{CreationViewModel, Media, Picker};
use crate::workspace::{Account, GalleryId, Price, Workspace};

pub(crate) const OPTIONS_PER_PAGE: usize = 4;

#[derive(Clone, Copy)]
pub(crate) struct PickerMenu {
  pub picker: Picker,
  pub start: usize,
}

pub(crate) fn view(
  media: Media,
  workspace: &mut Workspace,
  maybe_menu: Option<PickerMenu>,
  width: f32,
  height: f32,
) -> Node {
  let composer_width = (width - t::XL * 2.0).min(t::COMPOSER_WIDTH);
  let (composer, has_status) = composer(media, workspace, composer_width);
  let mut area = column().key("create-page").flex_1().items_center().gap(t::SM).pb(t::XL);
  if let Some(menu) = maybe_menu {
    area = area.child(row().flex_1()).child(picker_menu(media, workspace.model(), menu, composer_width));
  } else {
    let status_height = if has_status { t::FIELD_HEIGHT + t::SM } else { 0.0 };
    let gallery_height = height - t::COMPOSER_HEIGHT - status_height - t::XL - t::SM;
    area = area.child(gallery::view(workspace, GalleryId::Create(media), width, gallery_height));
  }
  area.child(composer).build()
}

fn composer(media: Media, workspace: &Workspace, width: f32) -> (Node, bool) {
  let model = workspace.model();
  let draft = model.draft(media);
  let mut toolbar = row().key("composer-tools").items_center().gap(t::SM);
  let available = Picker::applicable(media)
    .into_iter()
    .filter(|&picker| picker == Picker::Model || !model.choices(media, picker).is_empty());
  let mut count_slot = false;
  for picker in available {
    let choices = model.choices(media, picker);
    let maybe_selected = draft.selections.get(&picker).and_then(|id| choices.iter().find(|choice| &choice.id == id));
    let label = maybe_selected.map_or(picker.label(media), |choice| choice.label.as_str());
    let (width, icon) = picker_style(picker, media);
    let mut trigger = ui::control(format!("picker/{}", picker.key()), label)
      .w(Length::px(width))
      .bg(t::SUNKEN)
      .text_align(TextAlign::Left)
      .trailing_icon("down")
      .disabled(choices.is_empty());
    if !icon.is_empty() {
      trigger = trigger.leading_icon(icon);
    }
    if picker == Picker::Count {
      toolbar = toolbar.child(row().key("toolbar-space").flex_1());
      count_slot = true;
    }
    toolbar = toolbar.child(trigger.on_click(Action::TogglePicker(picker)));
  }
  let mut hint = if cfg!(target_os = "macos") {
    "⌘ + Enter to generate"
  } else {
    "Ctrl + Enter to generate"
  }
  .to_owned();
  if let Some(limit) = workspace.prompt_limit(media) {
    hint.push_str(&format!("  ·  {} / {limit}", draft.prompt.trim().chars().count()));
  }
  let problem = workspace.generate_problem(media);
  let mut retry = None;
  let status = match workspace.catalog_status(media) {
    Some(CatalogStatus::Loading) => Some(("Loading model catalog…", false)),
    Some(CatalogStatus::Failed(message)) => {
      retry = Some(("Retry models", Action::RetryModels(media)));
      Some((message.as_str(), true))
    },
    _ if !workspace.is_mock() => match problem {
      Some(reason) if reason != "Add a prompt before generating." => Some((reason, true)),
      _ if workspace.price(media) == Some(Price::Unavailable) => {
        retry = Some(("Retry price", Action::RetryPrice(media)));
        Some(("Credit estimate unavailable.", true))
      },
      _ => None,
    },
    _ => None,
  };
  let submit_label = if workspace.submitting(media) {
    "Submitting…".into()
  } else {
    match workspace.price(media) {
      Some(Price::Credits(n)) => format!("Generate · {n}"),
      _ if !workspace.is_mock() && matches!(workspace.account, Account::SignedOut) => "Sign in to generate".into(),
      _ => "Generate".into(),
    }
  };
  let generate = ui::control("generate", submit_label)
    .w(Length::px(if workspace.is_mock() { t::GENERATE_WIDTH } else { t::GENERATE_LIVE_W }))
    .primary()
    .leading_icon("spark")
    .disabled(problem.is_some() || workspace.submitting(media) || matches!(workspace.account, Account::Checking))
    .on_click(Action::Generate);
  let editor = text_input("prompt")
    .label("Prompt")
    .description(media.placeholder())
    .placeholder(media.placeholder())
    .value(&draft.prompt)
    .h(Length::px(t::EDITOR_HEIGHT))
    .on_change(Action::EditPrompt);
  let mut heading = row()
    .key("prompt-heading")
    .items_center()
    .gap(t::MD)
    .child(ui::hud("Prompt", t::INK))
    .child(row().key("prompt-heading-space").flex_1());
  if workspace.price(media) == Some(Price::Loading) {
    heading = heading.child(
      label_builder("Estimating credits…")
        .font_size(t::HUD_SIZE)
        .color(t::ACCENT_INK)
        .live(LivePoliteness::Polite)
        .build(),
    );
  } else if let Some(Price::Credits(n)) = workspace.price(media) {
    heading = heading.child(
      label_builder(format!("{n} credits"))
        .font_size(t::HUD_SIZE)
        .color(t::ACCENT_INK)
        .live(LivePoliteness::Polite)
        .build(),
    );
  }
  if !count_slot {
    toolbar = toolbar.child(row().key("toolbar-space").flex_1());
  }
  let mut composer = column()
    .key("composer")
    .w(Length::px(width))
    .padding(t::MD)
    .gap(t::SM)
    .bg(t::CONTROLS)
    .rounded(t::CONTROL_RADIUS)
    .border(t::LINE_W, t::LINE)
    .child(heading.child(ui::hud(&hint, t::MUTED)))
    .child(editor)
    .child(toolbar.child(generate));
  if let Some((message, error)) = status {
    let mut status_row = row().key("composer-status").items_center().gap(t::SM).child(
      column().flex_1().child(
        label_builder(message)
          .font_size(t::BODY_SIZE)
          .wrap(LabelWrap::Word)
          .max_h(Length::px(t::FIELD_HEIGHT))
          .color(if error { t::BAD } else { t::MUTED })
          .live(if error { LivePoliteness::Assertive } else { LivePoliteness::Polite })
          .build(),
      ),
    );
    if let Some((label, action)) = retry {
      status_row =
        status_row.child(ui::control("composer-retry", label).w(Length::px(t::GALLERY_ACTION_W)).on_click(action));
    }
    composer = composer.child(status_row);
  }
  (composer.build(), status.is_some())
}

fn picker_menu(media: Media, model: &dyn CreationViewModel, menu: PickerMenu, composer_width: f32) -> Node {
  let picker = menu.picker;
  let choices = model.choices(media, picker);
  let end = (menu.start + OPTIONS_PER_PAGE).min(choices.len());
  let mut options = column()
    .key("picker-options")
    .w(Length::px(if picker == Picker::Model { t::MODEL_MENU_WIDTH } else { t::MENU_WIDTH }))
    .padding(t::SM)
    .gap(t::XS)
    .bg(t::PANEL)
    .rounded(t::CONTROL_RADIUS)
    .border(t::LINE_W, t::CONTROL_EDGE)
    .child(row().key("options-title").px(t::SM).child(ui::hud(picker.label(media), t::MUTED)));
  let maybe_selected = model.draft(media).selections.get(&picker);
  for choice in choices.iter().skip(menu.start).take(OPTIONS_PER_PAGE) {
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
  if choices.len() > OPTIONS_PER_PAGE {
    options = options.child(
      row()
        .key("model-pages")
        .items_center()
        .gap(t::SM)
        .child(
          ui::control("previous-options", "Previous")
            .w(Length::px(t::LIGHTBOX_NAV_W))
            .disabled(menu.start == 0)
            .on_click(Action::PickerOffset(menu.start.saturating_sub(OPTIONS_PER_PAGE))),
        )
        .child(ui::hud(&format!("{}–{end} / {}", menu.start + 1, choices.len()), t::MUTED))
        .child(row().flex_1())
        .child(
          ui::control("more-options", "Next")
            .w(Length::px(t::LIGHTBOX_NAV_W))
            .disabled(end == choices.len())
            .on_click(Action::PickerOffset(end)),
        ),
    );
  }
  let mut position = row().key("picker-position").w(Length::px(composer_width));
  if picker == Picker::Count {
    position = position.justify_end().pr(t::GENERATE_LIVE_W + t::MD);
  } else {
    let offset = Picker::applicable(media)
      .into_iter()
      .take_while(|&other| other != picker)
      .filter(|&other| other == Picker::Model || !model.choices(media, other).is_empty())
      .map(|other| picker_style(other, media).0 + t::SM)
      .sum::<f32>();
    position = position.pl(t::MD + offset);
  }
  position.child(options).build()
}

fn picker_style(picker: Picker, media: Media) -> (f32, &'static str) {
  match picker {
    Picker::Model => (t::MODEL_WIDTH, "layers"),
    Picker::Aspect => (t::PICKER_WIDTH, "aspect"),
    Picker::Resolution if media == Media::Audio => (t::SAMPLE_RATE_WIDTH, "music"),
    Picker::Resolution => (t::PICKER_WIDTH, "resolution"),
    Picker::Format => (t::PICKER_WIDTH, "format"),
    Picker::Count => (t::COUNT_WIDTH, ""),
  }
}
