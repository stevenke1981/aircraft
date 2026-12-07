//! The shared Draw and Edit Image canvas, brushes, layers, and server editing controls.

use acme_core::{CursorHint, ImageFit, Logical, Painter, Point, Rect, Rgba8Image};
use acme_layout::Length;
use acme_style::{FontWeight, Styled, TextAlign};
use acme_ui::painter_bridge::theme_color;
use acme_ui::{LabelWrap, LivePoliteness, canvas, column, label_builder, row, text_input};
use artcraft_core::feed::types::MediaKind;

use super::{Brush, Ink, MAX_LAYERS, MAX_RADIUS, MIN_RADIUS, Mode, PaintAction, Task};
use crate::gallery;
use crate::server_tools::{Tool, view::JobCard};
use crate::shell::{Action, Page};
use crate::theme as t;
use crate::ui::{self, Node};

const RADIUS_STEP: i32 = 2;

pub(crate) struct Panel<'a> {
  pub mode: Mode,
  pub size: (u32, u32),
  pub image: Rgba8Image,
  pub cursor: Option<(u32, u32)>,
  pub brush: Brush,
  pub ink: Ink,
  pub radius: u32,
  pub layers: Vec<LayerInfo<'a>>,
  pub active: usize,
  pub undo: bool,
  pub redo: bool,
  pub has_mask: bool,
  pub has_image: bool,
  pub can_prompt: bool,
  pub can_inpaint: bool,
  pub pending: bool,
  pub prompt: &'a str,
  pub notice: Option<&'a str>,
  pub cloud_notice: Option<&'a str>,
  pub job: Option<JobCard>,
}

pub(crate) struct LayerInfo<'a> {
  pub name: &'a str,
  pub visible: bool,
}

pub(crate) fn view(panel: Panel<'_>, width: f32, height: f32) -> Node {
  let width = (width - 2.0 * t::XL).min(t::COMPOSER_WIDTH);
  let tools_width = t::LIGHTBOX_INFO_WIDTH;
  let stage_width = width - tools_width - t::LG;
  let work_height = height - 2.0 * t::MD - t::SM - line_height(t::DISPLAY_SIZE);
  column()
    .key("paint-workspace")
    .flex_1()
    .items_center()
    .py(t::MD)
    .gap(t::SM)
    .child(header(&panel, width))
    .child(
      row()
        .key("paint-workbench")
        .w(Length::px(width))
        .items_start()
        .gap(t::LG)
        .child(stage(&panel, stage_width, work_height))
        .child(tools(&panel, tools_width, work_height)),
    )
    .build()
}

fn header(panel: &Panel<'_>, width: f32) -> Node {
  let (current, other, page) = match panel.mode {
    Mode::Draw => ("Draw", "Edit Image", Page::EditImage),
    Mode::Edit => ("Edit Image", "Draw", Page::Draw),
  };
  row()
    .key("paint-heading")
    .w(Length::px(width))
    .items_center()
    .gap(t::MD)
    .child(ui::display(current))
    .child(row().flex_1())
    .child(ui::hud(&format!("{} × {} px", panel.size.0, panel.size.1), t::MUTED))
    .child(
      ui::control("paint-switch-page", other)
        .w(Length::px(t::GALLERY_ACTION_W))
        .leading_icon("pencil")
        .on_click(Action::Navigate(page)),
    )
    .build()
}

fn stage(panel: &Panel<'_>, width: f32, height: f32) -> Node {
  let editing = matches!(panel.mode, Mode::Edit);
  let maybe_job = if editing { panel.job.as_ref() } else { None };
  let edit_space = if editing {
    let cloud_status = if panel.cloud_notice.is_some() { t::NAV_COMPACT_HEIGHT + t::XS } else { 0.0 };
    2.0 * (t::SM + t::XS + t::LINE_W)
      + line_height(t::HUD_SIZE)
      + t::FIELD_HEIGHT
      + t::NAV_COMPACT_HEIGHT
      + t::SM
      + cloud_status
  } else {
    0.0
  };
  let notice = panel.notice;
  let notice_height = if notice.is_some() { t::FIELD_HEIGHT + t::SM } else { 0.0 };
  let job_height = if maybe_job.is_some() { t::FIELD_HEIGHT + 3.0 * t::SM } else { 0.0 };
  let well_height =
    (height - t::CONTROL_H - line_height(t::BODY_SIZE) - 2.0 * t::SM - edit_space - notice_height - job_height)
      .max(t::FIELD_HEIGHT);
  let ready = !panel.pending;
  let mut stage = column()
    .key("paint-stage")
    .w(Length::px(width))
    .gap(t::SM)
    .child(
      row()
        .key("paint-file-actions")
        .gap(t::XS)
        .child(control("paint-new", "New", PaintAction::New, t::COUNT_WIDTH, t::CONTROL_H, ready))
        .child(control(
          "paint-browse",
          "Open image",
          PaintAction::Browse,
          t::LIGHTBOX_NAV_W + t::MD,
          t::CONTROL_H,
          ready && panel.layers.len() < MAX_LAYERS,
        ))
        .child(control(
          "paint-save",
          "Save PNG",
          PaintAction::Save,
          t::LIGHTBOX_NAV_W - t::XS,
          t::CONTROL_H,
          ready && panel.has_image,
        ))
        .child(row().flex_1())
        .child(control("paint-undo", "Undo", PaintAction::Undo, t::COUNT_WIDTH, t::CONTROL_H, ready && panel.undo))
        .child(control("paint-redo", "Redo", PaintAction::Redo, t::COUNT_WIDTH, t::CONTROL_H, ready && panel.redo)),
    )
    .child(well(panel, width, well_height))
    .child(ui::body("Arrow keys move the cursor. Space or Enter paints.", t::MUTED));
  if editing {
    stage = stage.child(edit_composer(panel, width));
  }
  if let Some(notice) = notice {
    stage = stage.child(column().key("paint-notice").child(status(notice)));
  }
  if let Some(job) = maybe_job {
    stage = stage.child(edit_result(job, width));
  }
  stage.build()
}

fn well(panel: &Panel<'_>, width: f32, height: f32) -> Node {
  let source = (panel.size.0.max(1) as f32, panel.size.1.max(1) as f32);
  let inset = 2.0 * (t::SM + t::LINE_W);
  let scale = ((width - inset).max(1.0) / source.0).min((height - inset).max(1.0) / source.1);
  let draw_width = source.0 * scale;
  let draw_height = source.1 * scale;
  let image = panel.image.clone();
  let cursor = panel.cursor;
  let radius = panel.radius;
  let surface = canvas()
    .key("paint-surface")
    .size(draw_width, draw_height)
    .cursor(CursorHint::Pointer)
    .accessible_label("Drawing canvas")
    .disabled(panel.pending)
    .on_click(Action::Paint(PaintAction::Surface))
    .paint(move |painter, rect, _| {
      checker(painter, rect);
      painter.image_fit(rect, image.clone(), ImageFit::Fill);
      if let Some((x, y)) = cursor {
        let sx = rect.size.width.get() / source.0;
        let sy = rect.size.height.get() / source.1;
        let center =
          Point::new(rect.origin.x.get() + (x as f32 + 0.5) * sx, rect.origin.y.get() + (y as f32 + 0.5) * sy);
        let radius = (radius as f32 * sx.min(sy)).max(t::XS);
        painter.with_clip(rect, |painter| {
          painter.ring(center, radius + t::LINE_W, t::LINE_W, theme_color(t::SUNKEN));
          painter.ring(center, radius, t::LINE_W, theme_color(t::WHITE));
        });
      }
    })
    .build();
  column()
    .key("paint-image-well")
    .size(width, height)
    .padding(t::SM)
    .items_center()
    .justify_center()
    .flex_shrink(0.0)
    .bg(t::SUNKEN)
    .border(t::LINE_W, t::LINE)
    .rounded(t::CONTROL_RADIUS)
    .child(surface)
    .build()
}

fn checker(painter: &mut Painter<'_>, rect: Rect<Logical>) {
  painter.fill_rect(rect, theme_color(t::CANVAS_CHECK_LIGHT));
  let tile = t::XXL;
  let width = rect.size.width.get();
  let height = rect.size.height.get();
  let columns = (width / tile).ceil() as usize;
  let rows = (height / tile).ceil() as usize;
  for row in 0..rows {
    let y = row as f32 * tile;
    for column in (row % 2..columns).step_by(2) {
      let x = column as f32 * tile;
      painter.fill_rect(
        Rect::new(rect.origin.x.get() + x, rect.origin.y.get() + y, tile.min(width - x), tile.min(height - y)),
        theme_color(t::CANVAS_CHECK_DARK),
      );
    }
  }
}

fn edit_composer(panel: &Panel<'_>, width: f32) -> Node {
  let action_width = (width - 2.0 * (t::SM + t::LINE_W) - 2.0 * t::XS) / 3.0;
  let mut composer = column()
    .key("paint-edit")
    .w(Length::px(width))
    .padding(t::SM)
    .gap(t::XS)
    .bg(t::CONTROLS)
    .border(t::LINE_W, t::LINE)
    .rounded(t::CONTROL_RADIUS)
    .child(
      row()
        .key("paint-edit-heading")
        .items_center()
        .gap(t::XS)
        .child(ui::hud("Edit prompt", t::INK))
        .child(row().flex_1())
        .child(ui::hud("Nano Banana · Flux Pro 1 Fill", t::MUTED)),
    )
    .child(
      text_input("prompt")
        .label("Edit prompt")
        .placeholder("Describe the change…")
        .value(panel.prompt)
        .disabled(panel.pending)
        .h(Length::px(t::FIELD_HEIGHT))
        .on_change(Action::EditPrompt),
    )
    .child(
      row()
        .key("paint-edit-actions")
        .gap(t::XS)
        .child(
          ui::control("paint-submit-prompted", "Apply prompt")
            .w(Length::px(action_width))
            .h(Length::px(t::NAV_COMPACT_HEIGHT))
            .primary()
            .disabled(!panel.has_image || !panel.can_prompt || panel.pending)
            .on_click(Action::Paint(PaintAction::Submit(Task::Prompted))),
        )
        .child(control(
          "paint-submit-mask",
          "Inpaint mask",
          PaintAction::Submit(Task::Inpaint),
          action_width,
          t::NAV_COMPACT_HEIGHT,
          panel.has_image && panel.has_mask && panel.can_inpaint && !panel.pending,
        ))
        .child(control(
          "paint-clear-mask",
          "Clear mask",
          PaintAction::ClearMask,
          action_width,
          t::NAV_COMPACT_HEIGHT,
          panel.has_mask && !panel.pending,
        )),
    );
  if let Some(notice) = panel.cloud_notice {
    let mut line = row()
      .key("paint-cloud-notice")
      .h(Length::px(t::NAV_COMPACT_HEIGHT))
      .gap(t::XS)
      .items_center()
      .child(column().flex_1().child(status(notice)));
    if notice.starts_with("Sign in") {
      line = line.child(
        ui::control("paint-sign-in", "Sign in")
          .w(Length::px(t::LIGHTBOX_NAV_W))
          .h(Length::px(t::NAV_COMPACT_HEIGHT))
          .on_click(Action::SignIn),
      );
    }
    composer = composer.child(line);
  }
  composer.build()
}

fn edit_result(job: &JobCard, width: f32) -> Node {
  let mut info = row().key(format!("paint-result/{}", job.token)).items_center().gap(t::SM);
  if width > t::SPLASH_WIDTH / 2.0
    && let Some(thumb) = &job.thumbnail
  {
    info =
      info.child(gallery::preview_node(thumb, t::FIELD_HEIGHT, t::FIELD_HEIGHT, MediaKind::Image, &job.label, None));
  }
  info = info.child(column().flex_1().child(ui::hud(&job.label, t::INK)).child(status(&job.status)));
  if job.can_open {
    info = info.child(
      ui::control("paint-open-result", "Open result")
        .w(Length::px(t::LIGHTBOX_NAV_W))
        .h(Length::px(t::NAV_COMPACT_HEIGHT))
        .on_click(Action::ToolOpen(Tool::Canvas, job.token.clone())),
    );
  }
  if job.can_download {
    info = info.child(
      ui::control("paint-download-result", "Download")
        .w(Length::px(t::LIGHTBOX_NAV_W))
        .h(Length::px(t::NAV_COMPACT_HEIGHT))
        .on_click(Action::ToolDownload(Tool::Canvas, job.token.clone())),
    );
  }
  column()
    .key("paint-result-card")
    .w(Length::px(width))
    .padding(t::SM)
    .bg(t::PANEL)
    .border(t::LINE_W, t::LINE)
    .rounded(t::CONTROL_RADIUS)
    .child(info)
    .build()
}

fn tools(panel: &Panel<'_>, width: f32, height: f32) -> Node {
  let brush_height = 4.0 * t::NAV_COMPACT_HEIGHT + 4.0 * t::SM + t::XS + 2.0 * t::LINE_W;
  column()
    .key("paint-tools")
    .w(Length::px(width))
    .gap(t::SM)
    .child(brushes(panel, width))
    .child(layers(panel, width, height - brush_height - t::SM))
    .build()
}

fn brushes(panel: &Panel<'_>, width: f32) -> Node {
  let width = width - 2.0 * (t::SM + t::LINE_W);
  let mode_width = (width - t::XS) / 2.0;
  let upper = [(Brush::Paint, "Brush"), (Brush::Erase, "Eraser")];
  let lower = [(Brush::Mask, "Mask"), (Brush::MaskErase, "Erase mask")];
  column()
    .key("paint-brushes")
    .padding(t::SM)
    .gap(t::SM)
    .bg(t::CONTROLS)
    .border(t::LINE_W, t::LINE)
    .rounded(t::CONTROL_RADIUS)
    .child(
      column()
        .key("paint-brush-mode")
        .gap(t::XS)
        .child(brush_row(panel.brush, &upper, mode_width, !panel.pending))
        .child(brush_row(panel.brush, &lower, mode_width, !panel.pending)),
    )
    .child(
      row()
        .key("paint-radius")
        .items_center()
        .gap(t::XS)
        .child(ui::hud(&format!("Radius {} px", panel.radius), t::INK))
        .child(row().flex_1())
        .child(radius_button(
          "minus",
          "Decrease brush radius",
          -RADIUS_STEP,
          !panel.pending && panel.radius > MIN_RADIUS,
        ))
        .child(radius_button(
          "plus",
          "Increase brush radius",
          RADIUS_STEP,
          !panel.pending && panel.radius < MAX_RADIUS,
        )),
    )
    .child(palette(panel.ink, !panel.pending))
    .build()
}

fn radius_button(icon: &str, label: &str, step: i32, enabled: bool) -> Node {
  ui::icon_control(&format!("paint-radius/{icon}"), label, icon)
    .w(Length::px(t::NAV_COMPACT_HEIGHT))
    .h(Length::px(t::NAV_COMPACT_HEIGHT))
    .border(t::LINE_W, t::CONTROL_EDGE)
    .disabled(!enabled)
    .on_click(Action::Paint(PaintAction::Radius(step)))
}

fn brush_row(active: Brush, variants: &[(Brush, &str)], width: f32, enabled: bool) -> Node {
  let mut bar = row().gap(t::XS);
  for &(kind, name) in variants {
    let selected = kind == active;
    let border = if selected { t::ACCENT_INK } else { t::CONTROL_EDGE };
    bar = bar.child(
      ui::control(format!("paint-brush/{name}"), name)
        .w(Length::px(width))
        .h(Length::px(t::NAV_COMPACT_HEIGHT))
        .disabled(!enabled)
        .font_weight(if selected { FontWeight::SemiBold } else { FontWeight::Normal })
        .border(t::LINE_W, border)
        .with_accessibility_toggled(selected)
        .selected(selected)
        .on_click(Action::Paint(PaintAction::Brush(kind))),
    );
  }
  bar.build()
}

fn palette(active: Ink, enabled: bool) -> Node {
  let mut palette = row().key("paint-palette").items_center().gap(t::XS);
  for (ink, name) in [
    (Ink::Charcoal, "Charcoal"),
    (Ink::White, "White"),
    (Ink::Blue, "Blue"),
    (Ink::Red, "Red"),
    (Ink::Gold, "Gold"),
    (Ink::Green, "Green"),
  ] {
    let selected = active == ink;
    let border = if selected { t::WHITE } else { t::CONTROL_EDGE };
    palette = palette.child(
      ui::icon_control(&format!("paint-color/{name}"), name, if selected { "check" } else { "" })
        .w(Length::px(t::NAV_COMPACT_HEIGHT))
        .h(Length::px(t::NAV_COMPACT_HEIGHT))
        .disabled(!enabled)
        .bg(ink.token())
        .text_color(if matches!(ink, Ink::Charcoal) { t::WHITE } else { t::INVERT_FG })
        .border(t::LINE_W, border)
        .with_accessibility_toggled(selected)
        .on_click(Action::Paint(PaintAction::Color(ink))),
    );
  }
  palette.build()
}

fn layers(panel: &Panel<'_>, width: f32, height: f32) -> Node {
  let n = panel.layers.len();
  let inner = width - 2.0 * (t::SM + t::LINE_W);
  let one_column = (n + 2) as f32 * t::NAV_COMPACT_HEIGHT + (n.saturating_sub(1) as f32) * t::XS + 4.0 * t::SM;
  let columns = if height < one_column && n > 1 { 2 } else { 1 };
  let item_width = (inner - (columns - 1) as f32 * t::XS) / columns as f32;
  let action_width = (inner - 2.0 * t::XS) / 3.0;
  let ready = !panel.pending;
  let mut list = column().key("paint-layer-list").gap(t::XS);
  let order: Vec<_> = panel.layers.iter().enumerate().rev().collect();
  for (index, entries) in order.chunks(columns).enumerate() {
    let mut line = row().key(format!("paint-layer-row/{index}")).gap(t::XS);
    for &(index, layer) in entries {
      line = line.child(layer_row(layer, index, index == panel.active, item_width, ready));
    }
    list = list.child(line);
  }
  column()
    .key("paint-layers")
    .padding(t::SM)
    .gap(t::SM)
    .bg(t::CONTROLS)
    .border(t::LINE_W, t::LINE)
    .rounded(t::CONTROL_RADIUS)
    .child(
      row()
        .key("paint-layer-heading")
        .items_center()
        .gap(t::XS)
        .child(ui::hud("Layers", t::INK))
        .child(row().flex_1())
        .child(control(
          "paint-add-layer",
          "Add layer",
          PaintAction::AddLayer,
          t::LIGHTBOX_NAV_W,
          t::NAV_COMPACT_HEIGHT,
          ready && n < MAX_LAYERS,
        )),
    )
    .child(list)
    .child(
      row()
        .key("paint-arrange-layer")
        .gap(t::XS)
        .child(control(
          "paint-layer-up",
          "Up",
          PaintAction::ShiftLayer(1),
          action_width,
          t::NAV_COMPACT_HEIGHT,
          ready && panel.active + 1 < n,
        ))
        .child(control(
          "paint-layer-down",
          "Down",
          PaintAction::ShiftLayer(-1),
          action_width,
          t::NAV_COMPACT_HEIGHT,
          ready && panel.active > 0 && panel.active < n,
        ))
        .child(control(
          "paint-layer-remove",
          "Remove",
          PaintAction::RemoveLayer,
          action_width,
          t::NAV_COMPACT_HEIGHT,
          ready && n > 1,
        )),
    )
    .build()
}

fn layer_row(layer: &LayerInfo<'_>, index: usize, active: bool, width: f32, enabled: bool) -> Node {
  let border = if active { t::ACCENT_INK } else { t::CONTROL_EDGE };
  row()
    .key(format!("paint-layer/{index}"))
    .w(Length::px(width))
    .gap(t::XS)
    .child(
      ui::control(format!("paint-layer-select/{index}"), layer.name)
        .w(Length::px(width - t::NAV_COMPACT_HEIGHT - t::XS))
        .h(Length::px(t::NAV_COMPACT_HEIGHT))
        .disabled(!enabled)
        .text_align(TextAlign::Left)
        .font_weight(if active { FontWeight::SemiBold } else { FontWeight::Normal })
        .border(t::LINE_W, border)
        .with_accessibility_toggled(active)
        .selected(active)
        .on_click(Action::Paint(PaintAction::Layer(index))),
    )
    .child(
      ui::icon_control(
        &format!("paint-layer-visible/{index}"),
        &format!("{} visibility", layer.name),
        if layer.visible { "check" } else { "minimize" },
      )
      .w(Length::px(t::NAV_COMPACT_HEIGHT))
      .h(Length::px(t::NAV_COMPACT_HEIGHT))
      .disabled(!enabled)
      .border(t::LINE_W, t::CONTROL_EDGE)
      .with_accessibility_toggled(layer.visible)
      .on_click(Action::Paint(PaintAction::ToggleLayer(index))),
    )
    .build()
}

fn control(key: &str, name: &str, action: PaintAction, width: f32, height: f32, enabled: bool) -> Node {
  ui::control(key, name)
    .w(Length::px(width))
    .h(Length::px(height))
    .disabled(!enabled)
    .on_click(Action::Paint(action))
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

fn line_height(size: f32) -> f32 {
  (size * t::LINE_HEIGHT).ceil()
}
