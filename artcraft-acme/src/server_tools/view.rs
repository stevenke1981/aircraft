//! Shared source, settings, and result cards for the server tools.

use acme_layout::Length;
use acme_style::{FontWeight, Styled, TextAlign};
use acme_ui::{LabelWrap, LivePoliteness, column, label_builder, row, text_input};
use artcraft_core::feed::types::MediaKind;

use super::{Setting, Tool};
use crate::gallery;
use crate::shell::{self, Action, Page};
use crate::theme as t;
use crate::ui::{self, Node};
use crate::workspace::Thumbnail;

pub(crate) struct Panel<'a> {
  pub primary: &'a str,
  pub reference: &'a str,
  pub prompt: &'a str,
  pub prompt_supported: bool,
  pub submit: &'a str,
  pub can_submit: bool,
  pub can_upload: bool,
  pub settings: Vec<SettingControl>,
  pub notice: Option<&'a str>,
  pub jobs: Vec<JobCard>,
}

pub(crate) struct SettingControl {
  pub label: String,
  pub action: Setting,
}

pub(crate) struct JobCard {
  pub token: String,
  pub label: String,
  pub status: String,
  pub thumbnail: Option<Thumbnail>,
  pub can_open: bool,
  pub can_download: bool,
}

pub(crate) fn view(tool: Tool, panel: Panel<'_>, width: f32, height: f32) -> Node {
  let page = column().key("server-tool").flex_1().items_center();
  if unavailable(tool) {
    return page
      .justify_center()
      .child(
        shell::splash(width)
          .child(ui::display(tool.label()))
          .child(status(panel.notice.unwrap_or("Watermark removal is unavailable."))),
      )
      .build();
  }

  let width = content_width(width);
  let column_width = (width - t::LG) / 2.0;
  let headings_height = t::XL + t::LG + t::XS + ((t::DISPLAY_SIZE + t::BODY_SIZE) * t::LINE_HEIGHT).ceil();
  let work_height = (height - headings_height - t::SM).max(0.0);
  let results = results(tool, &panel.jobs, column_width, work_height);
  page
    .pt(t::XL)
    .pb(t::SM)
    .gap(t::LG)
    .child(
      column()
        .key("server-tool-heading")
        .w(Length::px(width))
        .gap(t::XS)
        .child(ui::display(tool.label()))
        .child(ui::body(tool.detail(), t::MUTED)),
    )
    .child(
      row()
        .key("server-tool-workbench")
        .w(Length::px(width))
        .items_start()
        .gap(t::LG)
        .child(composer(tool, panel, column_width, work_height))
        .child(results),
    )
    .build()
}

pub(crate) fn index(width: f32) -> Node {
  let width = content_width(width);
  let card_width = (width - t::MD * 2.0) / 3.0;
  let mut tools = column().key("server-tool-index-grid").w(Length::px(width)).gap(t::MD);
  for (index, group) in Tool::ALL.chunks(3).enumerate() {
    let mut cards = row().key(format!("server-tool-index-row/{index}")).gap(t::MD);
    for &tool in group {
      let detail = if unavailable(tool) { "Service unavailable." } else { tool.detail() };
      cards = cards.child(
        column()
          .key(tool.slug())
          .w(Length::px(card_width))
          .padding(t::MD)
          .gap(t::SM)
          .bg(t::PANEL)
          .border(t::LINE_W, t::LINE)
          .rounded(t::CONTROL_RADIUS)
          .child(
            ui::control(tool.slug(), tool.label())
              .full_width(true)
              .text_align(TextAlign::Left)
              .on_click(Action::Navigate(Page::Server(tool))),
          )
          .child(
            label_builder(detail)
              .font_size(t::BODY_SIZE)
              .color(t::MUTED)
              .wrap(LabelWrap::Word)
              .h(Length::px(t::FIELD_HEIGHT))
              .build(),
          ),
      );
    }
    tools = tools.child(cards);
  }
  column()
    .key("server-tool-index")
    .flex_1()
    .items_center()
    .pt(t::XL)
    .pb(t::SM)
    .gap(t::LG)
    .child(column().w(Length::px(width)).child(ui::display("Server tools")))
    .child(tools)
    .build()
}

fn composer(tool: Tool, panel: Panel<'_>, width: f32, height: f32) -> Node {
  let inner_width = width - 2.0 * (t::MD + t::LINE_W);
  let mut form = column()
    .key("server-tool-inputs")
    .w(Length::px(width))
    .padding(t::MD)
    .gap(t::MD)
    .bg(t::CONTROLS)
    .border(t::LINE_W, t::LINE)
    .rounded(t::CONTROL_RADIUS)
    .child(ui::hud("Inputs", t::INK))
    .child(source_slot(tool, false, panel.primary, panel.can_upload));
  if tool == Tool::BackgroundChange {
    form = form.child(source_slot(tool, true, panel.reference, panel.can_upload));
  }
  if matches!(tool, Tool::BackgroundChange | Tool::Object | Tool::World) {
    let editor_height = if height < t::LIGHTBOX_IMAGE_H { t::FIELD_HEIGHT } else { t::EDITOR_HEIGHT };
    form = form.child(
      column().key("server-tool-prompt").gap(t::XS).child(ui::hud("Prompt", t::INK)).child(
        text_input("prompt")
          .label("Prompt")
          .placeholder(if panel.prompt_supported {
            "Describe the result…"
          } else {
            "This model uses images only."
          })
          .value(if panel.prompt_supported { panel.prompt } else { "" })
          .disabled(!panel.prompt_supported)
          .h(Length::px(editor_height))
          .on_change(Action::EditPrompt),
      ),
    );
  }
  if !panel.settings.is_empty() {
    let control_width = if panel.settings.len() == 1 { inner_width } else { (inner_width - t::SM) / 2.0 };
    let mut settings = row().key("server-tool-settings").flex_wrap().gap(t::SM);
    for (index, setting) in panel.settings.into_iter().enumerate() {
      settings = settings.child(
        ui::control(format!("server-tool-setting/{index}"), setting.label)
          .w(Length::px(control_width))
          .text_align(TextAlign::Left)
          .on_click(Action::ToolSetting(tool, setting.action)),
      );
    }
    form = form.child(settings);
  }
  if let Some(notice) = panel.notice {
    form = form.child(status(notice));
  }
  let sign_in = !panel.can_upload && panel.notice.is_some_and(|notice| notice.starts_with("Sign in"));
  let (label, enabled, action) = if sign_in {
    ("Sign in to continue", true, Action::SignIn)
  } else {
    (panel.submit, panel.can_submit, Action::ToolSubmit(tool))
  };
  form
    .child(
      ui::control("server-tool-submit", label)
        .full_width(true)
        .primary()
        .disabled(!enabled)
        .on_click(action),
    )
    .build()
}

fn source_slot(tool: Tool, reference: bool, value: &str, enabled: bool) -> Node {
  let video = !reference && tool == Tool::BackgroundChange;
  let (key, label, action) = if reference {
    ("reference", "Reference image", if value.is_empty() { "Choose reference" } else { "Change reference" })
  } else if video {
    ("source", "Source video", if value.is_empty() { "Choose video" } else { "Change video" })
  } else {
    ("source", "Source image", if value.is_empty() { "Choose image" } else { "Change image" })
  };
  row()
    .key(key)
    .gap(t::SM)
    .items_center()
    .child(
      column().flex_1().gap(t::XS).child(ui::hud(label, t::INK)).child(
        label_builder(if value.is_empty() { "No file selected" } else { value })
          .font_size(t::BODY_SIZE)
          .color(t::MUTED)
          .truncate(true)
          .live(LivePoliteness::Polite)
          .build(),
      ),
    )
    .child(
      ui::control(format!("select/{key}"), action)
        .w(Length::px(t::GALLERY_ACTION_W))
        .disabled(!enabled)
        .on_click(Action::ToolPick(tool, reference)),
    )
    .build()
}

fn results(tool: Tool, jobs: &[JobCard], width: f32, height: f32) -> Node {
  let mut list = column().key("server-tool-results").w(Length::px(width)).gap(t::SM).child(
    row()
      .key("server-tool-results-heading")
      .items_center()
      .child(ui::hud("Recent jobs", t::INK))
      .child(row().flex_1())
      .child(
        ui::control("server-tool-library", "Open Library")
          .w(Length::px(t::GALLERY_ACTION_W))
          .on_click(Action::Navigate(Page::Library)),
      ),
  );
  if jobs.is_empty() {
    return list
      .child(
        column()
          .key("server-tool-empty")
          .w(Length::px(width))
          .min_h(Length::px(t::HOME_CARD_H))
          .items_center()
          .justify_center()
          .bg(t::PANEL)
          .border(t::LINE_W, t::LINE)
          .rounded(t::CONTROL_RADIUS)
          .child(status("New jobs will appear here.")),
      )
      .build();
  }

  let mut remaining = height - t::CONTROL_H - t::SM - t::FIELD_HEIGHT;
  let mut visible = 0;
  for (index, job) in jobs.iter().enumerate() {
    let lines = (t::TEXT_SIZE * t::LINE_HEIGHT).ceil() + t::FIELD_HEIGHT + t::XS;
    let body_height = if job.thumbnail.is_some() { lines.max(t::GALLERY_PREVIEW_H) } else { lines };
    let footer_height = if job.can_open || job.can_download { t::CONTROL_H + t::SM } else { 0.0 };
    let card_height = body_height + footer_height + 2.0 * (t::MD + t::LINE_W);
    if index > 0 && card_height > remaining {
      break;
    }
    list = list.child(job_card(tool, job, width));
    visible = index + 1;
    remaining -= card_height + t::SM;
  }
  if visible < jobs.len() {
    list = list.child(status(&format!("Showing {visible} of {} recent jobs", jobs.len())));
  }
  list.build()
}

fn job_card(tool: Tool, job: &JobCard, width: f32) -> Node {
  let mut summary = row().gap(t::MD).items_center();
  if let Some(thumbnail) = &job.thumbnail {
    let kind = if tool == Tool::BackgroundChange { MediaKind::Video } else { MediaKind::Image };
    summary =
      summary.child(gallery::preview_node(thumbnail, t::PICKER_WIDTH, t::GALLERY_PREVIEW_H, kind, &job.label, None));
  }
  summary = summary.child(
    column()
      .key("server-job-detail")
      .flex_1()
      .gap(t::XS)
      .child(
        label_builder(&job.label)
          .font_size(t::TEXT_SIZE)
          .font_weight(FontWeight::SemiBold)
          .color(t::INK)
          .truncate(true)
          .build(),
      )
      .child(status(&job.status)),
  );
  let mut card = column()
    .key(format!("server-job/{}", job.token))
    .w(Length::px(width))
    .bg(t::PANEL)
    .border(t::LINE_W, t::LINE)
    .rounded(t::CONTROL_RADIUS)
    .padding(t::MD)
    .gap(t::SM)
    .child(summary);
  if job.can_open || job.can_download {
    let mut actions = row().key("server-job-actions").justify_end().gap(t::SM);
    if job.can_open {
      let label = match tool {
        Tool::Object | Tool::World => "Open in browser",
        _ => "Open result",
      };
      actions = actions.child(
        ui::control("server-job-open", label)
          .w(Length::px(t::GALLERY_ACTION_W))
          .on_click(Action::ToolOpen(tool, job.token.clone())),
      );
    }
    if job.can_download {
      actions = actions.child(
        ui::control("server-job-download", "Download")
          .w(Length::px(t::GALLERY_ACTION_W))
          .on_click(Action::ToolDownload(tool, job.token.clone())),
      );
    }
    card = card.child(actions);
  }
  card.build()
}

fn status(text: &str) -> Node {
  label_builder(text)
    .font_size(t::BODY_SIZE)
    .color(t::MUTED)
    .wrap(LabelWrap::Word)
    .max_h(Length::px(t::FIELD_HEIGHT))
    .live(LivePoliteness::Polite)
    .build()
}

fn content_width(width: f32) -> f32 {
  (width - 2.0 * t::XL).min(t::COMPOSER_WIDTH)
}

fn unavailable(tool: Tool) -> bool {
  matches!(tool, Tool::ImageWatermark | Tool::VideoWatermark)
}
