//! The local video preview, frame extraction controls, and clip timeline.

use acme_core::{Rect, Rgba8Image};
use acme_layout::Length;
use acme_style::{Styled, TextAlign};
use acme_ui::painter_bridge::theme_color;
use acme_ui::{LabelWrap, LivePoliteness, canvas, column, label_builder, row};
use artcraft_core::feed::types::MediaKind;

use super::{LocalAction, MAX_INTERVAL_MILLIS, MAX_PIECES, MAX_SHOTS, MIN_INTERVAL_MILLIS, Mode};
use crate::gallery;
use crate::shell::Action;
use crate::theme as t;
use crate::ui::{self, Node};
use crate::workspace::Thumbnail;

const TRANSPORT_STEP_MILLIS: i64 = 100;
const INTERVAL_STEP_MILLIS: i32 = 100;

pub(crate) struct Panel {
  pub name: String,
  pub note: Option<String>,
  pub preview: Option<Rgba8Image>,
  pub preview_failed: bool,
  pub elapsed: u64,
  pub duration: u64,
  pub selected: usize,
  pub playing: bool,
  pub busy: bool,
  pub can_save: bool,
  pub can_undo: bool,
  pub can_redo: bool,
  pub count: u16,
  pub interval: u64,
  pub timeline: Vec<Segment>,
  pub frames: Vec<Shot>,
}

pub(crate) struct Segment {
  pub name: String,
  pub millis: u64,
}

pub(crate) struct Shot {
  pub millis: u64,
  pub image: Rgba8Image,
}

pub(crate) fn view(mode: Mode, panel: Panel, width: f32, height: f32) -> Node {
  let width = (width - t::XL * 2.0).min(t::COMPOSER_WIDTH);
  let preview_width = (width - t::LG) * 0.55;
  let tools_width = width - t::LG - preview_width;
  let notice_height = if panel.note.is_some() { t::FIELD_HEIGHT + t::MD } else { 0.0 };
  let work_height = height - t::XL - t::MD - t::LG - (t::DISPLAY_SIZE * t::LINE_HEIGHT).ceil() - notice_height;
  let mut page = column()
    .key("local-media")
    .flex_1()
    .items_center()
    .pt(t::XL)
    .pb(t::LG)
    .gap(t::MD)
    .child(header(&mode, &panel, width));
  if let Some(note) = &panel.note {
    page = page.child(column().w(Length::px(width)).child(status(note, t::ACCENT_INK)));
  }
  let tools = match &mode {
    Mode::Frames => extractor(&panel, tools_width, work_height),
    Mode::Editor => editor(&panel, tools_width, work_height),
  };
  page
    .child(
      row()
        .key("local-media-workbench")
        .w(Length::px(width))
        .items_start()
        .gap(t::LG)
        .child(preview(&mode, &panel, preview_width, work_height))
        .child(tools),
    )
    .build()
}

fn header(mode: &Mode, panel: &Panel, width: f32) -> Node {
  let busy = panel.busy;
  let (title, browse) = match mode {
    Mode::Frames => ("Frame Extractor", "Open video"),
    Mode::Editor => ("Video Editor", "Add video"),
  };
  let mut toolbar = row()
    .key("local-media-heading")
    .w(Length::px(width))
    .items_center()
    .gap(t::SM)
    .child(ui::display(title))
    .child(row().flex_1());
  if matches!(mode, Mode::Editor) {
    toolbar = toolbar
      .child(button("local-undo", "Undo", LocalAction::Undo, t::LIGHTBOX_NAV_W, !busy && panel.can_undo))
      .child(button("local-redo", "Redo", LocalAction::Redo, t::LIGHTBOX_NAV_W, !busy && panel.can_redo));
  }
  toolbar
    .child(
      ui::control("local-browse", browse)
        .w(Length::px(t::GALLERY_ACTION_W))
        .leading_icon("video")
        .primary()
        .disabled(busy)
        .on_click(Action::Local(LocalAction::Browse)),
    )
    .build()
}

fn preview(mode: &Mode, panel: &Panel, width: f32, height: f32) -> Node {
  let inner = panel_width(width);
  let can_seek = panel.duration > 0 && !panel.busy;
  let other_height = t::MD * 2.0 + t::SM * 5.0 + t::CONTROL_H * 2.0 + t::FIELD_HEIGHT;
  let picture_height =
    (inner * 9.0 / 16.0).min(t::LIGHTBOX_IMAGE_H).min((height - other_height).max(t::GALLERY_PREVIEW_H));
  let picture = if let Some(image) = &panel.preview {
    gallery::preview_node(
      &Thumbnail::Ready(image.clone()),
      inner,
      picture_height,
      MediaKind::Video,
      "Current video frame",
      None,
    )
  } else {
    let detail = if panel.preview_failed {
      "Video preview unavailable."
    } else if panel.busy || panel.duration > 0 {
      "Loading video frame…"
    } else {
      "Open a video to preview it."
    };
    column()
      .key("local-preview-empty")
      .size(inner, picture_height)
      .bg(t::SUNKEN)
      .items_center()
      .justify_center()
      .child(ui::body(detail, t::MUTED))
      .build()
  };
  let step_width = (inner - 2.0 * t::SM) / 3.0;
  let play = if panel.playing { "Pause" } else { "Play" };
  let name = if panel.name.is_empty() { "Video preview" } else { &panel.name };
  let mut view = surface("local-preview", width)
    .child(
      row()
        .key("local-preview-label")
        .gap(t::MD)
        .items_center()
        .child(
          column()
            .flex_1()
            .child(label_builder(name).font_size(t::BODY_SIZE).color(t::INK).truncate(true).build()),
        )
        .child(ui::hud(&format!("{} / {}", timestamp(panel.elapsed), timestamp(panel.duration)), t::MUTED)),
    )
    .child(picture)
    .child(
      row()
        .key("local-transport")
        .gap(t::SM)
        .child(button(
          "local-step-back",
          "Back 0.1 s",
          LocalAction::Step(-TRANSPORT_STEP_MILLIS),
          step_width,
          can_seek && panel.elapsed > 0,
        ))
        .child(button("local-play", play, LocalAction::Play, step_width, can_seek))
        .child(button(
          "local-step-ahead",
          "Ahead 0.1 s",
          LocalAction::Step(TRANSPORT_STEP_MILLIS),
          step_width,
          can_seek && panel.elapsed < panel.duration,
        )),
    );
  if panel.duration > 0 {
    view = view.child(seek_bar(panel, inner, can_seek)).child(ui::body(
      if matches!(mode, Mode::Editor) {
        "Silent preview. Export includes source audio."
      } else {
        "Silent video preview."
      },
      t::MUTED,
    ));
  }
  view.build()
}

fn seek_bar(panel: &Panel, width: f32, enabled: bool) -> Node {
  let fraction = (panel.elapsed.min(panel.duration) as f64 / panel.duration.max(1) as f64) as f32;
  let mut slider = canvas().key("local-seek-position").size(width, t::XXL).accessible_label(format!(
    "Seek · {} of {}",
    timestamp(panel.elapsed),
    timestamp(panel.duration)
  ));
  if enabled {
    slider = slider.on_click(Action::Local(LocalAction::Scrub { millis: panel.elapsed, duration: panel.duration }));
  }
  let cursor = slider
    .paint(move |painter, rect, _| {
      let x = rect.origin.x.get() + t::XS;
      let y = rect.origin.y.get() + rect.size.height.get() * 0.5;
      let track = rect.size.width.get() - t::XS * 2.0;
      let progress = track * fraction;
      painter.fill_rect(Rect::new(x, y - t::LINE_W, track, t::FOCUS_W), theme_color(t::CONTROL_EDGE));
      painter.fill_rect(Rect::new(x, y - t::LINE_W, progress, t::FOCUS_W), theme_color(t::ACCENT));
      painter.rounded_rect(Rect::new(x + progress - t::XS, y - t::XS, t::SM, t::SM), t::XS, theme_color(t::INK));
    })
    .build();
  let mut stops = row().key("local-seek-buttons").gap(t::XS);
  let stop_width = (width - 4.0 * t::XS) / 5.0;
  for (index, label) in ["Start", "25%", "50%", "75%", "End"].into_iter().enumerate() {
    let millis = ((panel.duration as u128 * index as u128) / 4) as u64;
    stops = stops.child(button(format!("local-seek/{index}"), label, LocalAction::Seek(millis), stop_width, enabled));
  }
  column()
    .key("local-seek")
    .gap(t::XS)
    .child(ui::hud("Seek", t::MUTED))
    .child(cursor)
    .child(stops)
    .build()
}

fn extractor(panel: &Panel, width: f32, height: f32) -> Node {
  let inner = panel_width(width);
  let ready = panel.duration > 0 && !panel.busy;
  let action_width = (inner - t::SM) / 2.0;
  let extract = if panel.busy { "Working…" } else { "Extract frames" };
  let mut form = surface("local-extractor", width)
    .child(ui::hud("Extraction", t::INK))
    .child(adjustment(
      "local-frame-count",
      &format!("{} frames", panel.count),
      ("Fewer frames", LocalAction::Count(-1), panel.count > 1),
      ("More frames", LocalAction::Count(1), panel.count < MAX_SHOTS),
      inner,
      ready,
    ))
    .child(adjustment(
      "local-frame-spacing",
      &format!("{} ms apart", panel.interval),
      ("Shorter gap", LocalAction::Interval(-INTERVAL_STEP_MILLIS), panel.interval > MIN_INTERVAL_MILLIS),
      ("Longer gap", LocalAction::Interval(INTERVAL_STEP_MILLIS), panel.interval < MAX_INTERVAL_MILLIS),
      inner,
      ready,
    ))
    .child(
      row()
        .key("local-frame-actions")
        .gap(t::SM)
        .child(
          ui::control("local-extract", extract)
            .w(Length::px(action_width))
            .primary()
            .disabled(!ready)
            .on_click(Action::Local(LocalAction::Extract)),
        )
        .child(button(
          "local-save-frame",
          "Save playhead PNG",
          LocalAction::SaveFrame,
          action_width,
          panel.can_save && !panel.busy,
        )),
    );
  if !panel.frames.is_empty() {
    form = form.child(frame_strip(panel, inner, height >= t::GALLERY_MIN_HEIGHT + t::GALLERY_PREVIEW_H));
  }
  form.build()
}

fn adjustment(
  key: &str,
  value: &str,
  decrease: (&str, LocalAction, bool),
  increase: (&str, LocalAction, bool),
  width: f32,
  enabled: bool,
) -> Node {
  let control_width = (width - t::SM) / 2.0;
  column()
    .key(key)
    .gap(t::XS)
    .child(ui::hud(value, t::MUTED))
    .child(
      row()
        .gap(t::SM)
        .child(button("decrease", decrease.0, decrease.1, control_width, enabled && decrease.2))
        .child(button("increase", increase.0, increase.1, control_width, enabled && increase.2)),
    )
    .build()
}

fn frame_strip(panel: &Panel, width: f32, show_thumbnails: bool) -> Node {
  let selected = panel.selected.min(panel.frames.len() - 1);
  let picked = &panel.frames[selected];
  let mut strip = column().key("local-extracted-frames").gap(t::SM).child(status(
    &format!("Frame {} of {} · {}", selected + 1, panel.frames.len(), timestamp(picked.millis)),
    t::MUTED,
  ));
  if show_thumbnails {
    let limit = ((width + t::XS) / t::LIGHTBOX_NAV_W).floor().max(1.0) as usize;
    let range = selection_window(panel.frames.len(), selected, limit);
    let item_width = (width - (limit - 1) as f32 * t::XS) / limit as f32;
    let mut cards = row().key("local-frame-strip").gap(t::XS);
    for (index, shot) in panel.frames.iter().enumerate().skip(range.start).take(range.len()) {
      let title = format!("Frame {}", index + 1);
      let preview = gallery::preview_node(
        &Thumbnail::Ready(shot.image.clone()),
        item_width,
        item_width * 9.0 / 16.0,
        MediaKind::Image,
        &format!("{} at {}", title, timestamp(shot.millis)),
        None,
      );
      cards = cards.child(
        column()
          .key(format!("local-frame/{index}"))
          .w(Length::px(item_width))
          .gap(t::XS)
          .child(preview)
          .child(
            ui::control(format!("local-frame-select/{index}"), title)
              .w(Length::px(item_width))
              .with_accessibility_toggled(index == selected)
              .selected(index == selected)
              .disabled(panel.busy)
              .on_click(Action::Local(LocalAction::SelectFrame(index))),
          ),
      );
    }
    strip = strip.child(cards);
  }
  strip
    .child(neighbors(
      "frames",
      ("Previous frame", LocalAction::SelectFrame(selected.saturating_sub(1))),
      ("Next frame", LocalAction::SelectFrame(selected + 1)),
      selected,
      panel.frames.len(),
      width,
      !panel.busy,
    ))
    .build()
}

fn editor(panel: &Panel, width: f32, height: f32) -> Node {
  let inner = panel_width(width);
  let len = panel.timeline.len();
  let selected = panel.selected.min(len.saturating_sub(1));
  let ready = len > 0 && panel.duration > 0 && !panel.busy;
  let controls_height = t::CONTROL_H * 4.0 + t::SM * 7.0 + t::MD * 2.0 + t::FIELD_HEIGHT;
  let visible = (((height - controls_height) / (t::CONTROL_H + t::XS)).floor() as usize).clamp(1, 6);
  let total = panel.timeline.iter().fold(0_u64, |total, clip| total.saturating_add(clip.millis));
  let mut view = surface("local-editor", width).child(
    row()
      .items_center()
      .child(ui::hud("Clip timeline", t::INK))
      .child(row().flex_1())
      .child(ui::hud(&timestamp(total), t::MUTED)),
  );
  if len > 0 {
    view = view.child(track_map(&panel.timeline, total, selected, inner));
    let range = selection_window(len, selected, visible);
    let mut clips = column().key("local-timeline-clips").gap(t::XS);
    for (index, clip) in panel.timeline.iter().enumerate().skip(range.start).take(range.len()) {
      clips = clips.child(
        ui::control(
          format!("local-clip/{index}"),
          format!("{} · {} · {}", index + 1, timestamp(clip.millis), clip.name),
        )
        .w(Length::px(inner))
        .text_align(TextAlign::Left)
        .with_accessibility_toggled(index == selected)
        .selected(index == selected)
        .disabled(panel.busy)
        .on_click(Action::Local(LocalAction::Select(index))),
      );
    }
    view = view.child(clips);
    if len > visible {
      view = view.child(neighbors(
        "clips",
        ("Previous clip", LocalAction::Select(selected.saturating_sub(1))),
        ("Next clip", LocalAction::Select(selected + 1)),
        selected,
        len,
        inner,
        !panel.busy,
      ));
    }
  } else {
    view = view.child(ui::body("Add a video to start a sequence.", t::MUTED));
  }
  let unit = (inner - t::SM * 2.0) / 3.0;
  let clip_start = panel.timeline.iter().take(selected).fold(0_u64, |time, clip| time.saturating_add(clip.millis));
  let within = panel
    .timeline
    .get(selected)
    .is_some_and(|clip| panel.elapsed > clip_start && panel.elapsed < clip_start.saturating_add(clip.millis));
  view
    .child(
      row()
        .key("local-trim-actions")
        .gap(t::SM)
        .child(button("local-mark-in", "Mark in", LocalAction::MarkIn, unit, ready && within))
        .child(button("local-mark-out", "Mark out", LocalAction::MarkOut, unit, ready && within))
        .child(button("local-split", "Split", LocalAction::Split, unit, ready && within && len < MAX_PIECES)),
    )
    .child(
      row()
        .key("local-sequence-actions")
        .gap(t::SM)
        .child(button("local-move-earlier", "Earlier", LocalAction::MoveEarlier, unit, ready && selected > 0))
        .child(button("local-move-later", "Later", LocalAction::MoveLater, unit, ready && selected + 1 < len))
        .child(button("local-remove", "Remove", LocalAction::Remove, unit, ready)),
    )
    .child(
      ui::control("local-export", if panel.busy { "Working…" } else { "Export MP4" })
        .full_width(true)
        .primary()
        .disabled(!panel.can_save || panel.busy)
        .on_click(Action::Local(LocalAction::Export)),
    )
    .build()
}

fn track_map(clips: &[Segment], total: u64, selected: usize, width: f32) -> Node {
  let lengths: Vec<u64> = clips.iter().map(|clip| clip.millis).collect();
  canvas()
    .key("local-timeline-strip")
    .size(width, t::SM)
    .accessible_label(format!("{} clips, total {}", clips.len(), timestamp(total)))
    .paint(move |painter, rect, _| {
      painter.fill_rect(rect, theme_color(t::SUNKEN));
      let mut elapsed = 0_u64;
      for (index, &length) in lengths.iter().enumerate() {
        let start = rect.size.width.get() * (elapsed as f64 / total.max(1) as f64) as f32;
        elapsed = elapsed.saturating_add(length);
        let end = rect.size.width.get() * (elapsed as f64 / total.max(1) as f64) as f32;
        let fill = if index == selected { t::ACCENT } else { t::CONTROL_EDGE };
        let part_width = (end - start - t::LINE_W).max(0.0);
        painter.fill_rect(
          Rect::new(rect.origin.x.get() + start, rect.origin.y.get(), part_width, rect.size.height.get()),
          theme_color(fill),
        );
      }
    })
    .build()
}

fn selection_window(len: usize, selected: usize, view_count: usize) -> std::ops::Range<usize> {
  let start = selected.saturating_sub(view_count / 2).min(len.saturating_sub(view_count));
  start..(start + view_count).min(len)
}

fn neighbors(
  key: &str,
  previous: (&str, LocalAction),
  next: (&str, LocalAction),
  selected: usize,
  len: usize,
  width: f32,
  enabled: bool,
) -> Node {
  let width = (width - t::SM) / 2.0;
  row()
    .key(format!("local-neighbors/{key}"))
    .gap(t::SM)
    .child(button("previous", previous.0, previous.1, width, enabled && selected > 0))
    .child(button("next", next.0, next.1, width, enabled && selected + 1 < len))
    .build()
}

fn surface(key: &str, width: f32) -> acme_ui::ContainerBuilder<Action> {
  column()
    .key(key)
    .w(Length::px(width))
    .padding(t::MD)
    .gap(t::SM)
    .bg(t::PANEL)
    .border(t::LINE_W, t::LINE)
    .rounded(t::CONTROL_RADIUS)
}

fn panel_width(width: f32) -> f32 {
  width - (t::MD + t::LINE_W) * 2.0
}

fn button(key: impl Into<String>, label: &str, action: LocalAction, width: f32, enabled: bool) -> Node {
  ui::control(key, label).w(Length::px(width)).disabled(!enabled).on_click(Action::Local(action))
}

fn status(text: &str, ink: acme_theme::ThemeColor) -> Node {
  label_builder(text)
    .font_size(t::BODY_SIZE)
    .color(ink)
    .wrap(LabelWrap::Word)
    .max_h(Length::px(t::FIELD_HEIGHT))
    .live(LivePoliteness::Polite)
    .build()
}

fn timestamp(millis: u64) -> String {
  let hours = millis / 3_600_000;
  let minutes = (millis / 60_000) % 60;
  let seconds = (millis / 1_000) % 60;
  let remainder = millis % 1_000;
  if hours == 0 {
    format!("{minutes:02}:{seconds:02}.{remainder:03}")
  } else {
    format!("{hours}:{minutes:02}:{seconds:02}.{remainder:03}")
  }
}
