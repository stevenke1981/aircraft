//! A bounded, responsive page of the current feed or Library.

use acme_layout::Length;
use acme_style::Styled;
use acme_ui::{LabelWrap, LivePoliteness, canvas, column, label_builder, row};
use artcraft_core::feed::types::{FailedJob, FeedItem, MediaKind, PendingJob, pending_status};

use crate::shell::{self, Action};
use crate::theme as t;
use crate::ui::{self, Node};
use crate::workspace::{Account, GalleryId, Thumbnail, Workspace};

const MAX_COLUMNS: usize = 6;
const MAX_ROWS: usize = 5;

#[derive(Clone, Copy)]
enum Card<'a> {
  Pending(&'a PendingJob),
  Failed(&'a FailedJob),
  Finished(&'a FeedItem),
}

pub(crate) fn view(workspace: &mut Workspace, id: GalleryId, width: f32, height: f32) -> Node {
  if !workspace.can_read_media() {
    return empty(workspace, id, width, height);
  }
  let gallery = workspace.gallery(id);
  let columns =
    (((width - t::XL * 2.0 + t::MD) / (t::GALLERY_CARD_W + t::MD)).floor() as usize).clamp(1, MAX_COLUMNS);
  let maybe_jobs_error = workspace.maybe_jobs_error.filter(|_| matches!(id, GalleryId::Create(_)));
  let status_height = if gallery.maybe_error.is_some() || maybe_jobs_error.is_some() {
    t::FIELD_HEIGHT
  } else {
    0.0
  };
  let rows = (((height - t::GALLERY_BAR_H - t::CONTROL_H - t::XL - status_height) / (t::GALLERY_CARD_H + t::SM))
    .floor() as usize)
    .clamp(1, MAX_ROWS);
  let capacity = rows * columns;
  let total = gallery.total();
  let start = gallery.offset.min(total.saturating_sub(1));
  let end = (start + capacity).min(total);
  let loading = gallery.store.loading;
  let has_more = gallery.store.has_more;
  let maybe_error = gallery.maybe_error.clone();
  if total == 0 && maybe_error.is_none() && maybe_jobs_error.is_none() && !has_more {
    return empty(workspace, id, width, height);
  }
  let media_width = (width - t::XL * 2.0 - t::MD * (columns - 1) as f32) / columns as f32;
  let items = visible_cards(workspace, id, start, capacity);
  let mut content = column().key("gallery").w(Length::px(width)).flex_1().px(t::XL).pt(t::SM).gap(t::SM);
  let title = match id {
    GalleryId::Create(_) => "Generation history",
    GalleryId::Library => "Files",
  };
  let summary = if total > 0 {
    format!("{}–{} of {} loaded", start + 1, end, total)
  } else {
    String::new()
  };
  content = content.child(
    row()
      .key("gallery-header")
      .items_center()
      .h(Length::px(t::GALLERY_BAR_H))
      .child(ui::hud(title, t::INK))
      .child(row().flex_1())
      .child(
        label_builder(summary.to_uppercase())
          .font_size(t::HUD_SIZE)
          .color(t::MUTED)
          .live(LivePoliteness::Polite)
          .build(),
      ),
  );
  for (row_index, cards) in items.chunks(columns).enumerate() {
    let mut grid_row = row().key(format!("gallery-row/{row_index}")).gap(t::MD);
    for card in cards {
      grid_row = grid_row.child(card_view(id, card, media_width));
    }
    content = content.child(grid_row);
  }

  if let Some(error) = maybe_error {
    content = content.child(
      label_builder(format!("Couldn’t load media. {error}"))
        .wrap(LabelWrap::Word)
        .font_size(t::BODY_SIZE)
        .color(t::BAD)
        .live(LivePoliteness::Assertive)
        .max_h(Length::px(t::FIELD_HEIGHT))
        .build(),
    );
  } else if let Some(error) = maybe_jobs_error {
    content = content.child(ui::body(error, t::BAD));
  }

  if start > 0 || end < total || has_more || loading {
    let mut paging = row().key("gallery-paging").justify_end().gap(t::SM);
    if start > 0 {
      paging = paging.child(
        ui::control("gallery-prev", "Previous page")
          .w(Length::px(t::GALLERY_ACTION_W))
          .on_click(Action::GalleryOffset(id, start.saturating_sub(capacity))),
      );
    }
    if end < total {
      paging = paging.child(
        ui::control("gallery-next", "Next page")
          .w(Length::px(t::GALLERY_ACTION_W))
          .on_click(Action::GalleryOffset(id, end)),
      );
    } else if has_more || loading {
      let label = if loading {
        "Loading…"
      } else if workspace.gallery(id).maybe_error.is_some() {
        "Retry loading"
      } else {
        "Load more"
      };
      paging = paging.child(
        ui::control("gallery-load", label)
          .w(Length::px(t::GALLERY_ACTION_W))
          .disabled(loading)
          .on_click(Action::MoreMedia(id, total)),
      );
    }
    content = content.child(paging);
  }
  content.build()
}

/// Cards are clipped by pagination before asking for any textures.
fn visible_cards(workspace: &mut Workspace, id: GalleryId, start: usize, capacity: usize) -> Vec<CardView> {
  let gallery = workspace.gallery(id);
  let store = &gallery.store;
  let mut finished: Vec<_> = store.items.iter().collect();
  finished.sort_by_key(|item| std::cmp::Reverse(item.created_at));
  let selection: Vec<_> = store
    .pending
    .iter()
    .map(Card::Pending)
    .chain(store.failed.iter().map(Card::Failed))
    .chain(finished.into_iter().map(Card::Finished))
    .skip(start)
    .take(capacity)
    .map(|card| match card {
      Card::Pending(job) => CardView::Pending(job.clone()),
      Card::Failed(job) => CardView::Failed(job.clone()),
      Card::Finished(item) => CardView::Finished(item.clone(), Thumbnail::Loading, None),
    })
    .collect();
  selection
    .into_iter()
    .map(|card| match card {
      CardView::Finished(item, _, _) => {
        let asset = workspace.asset_kind(&item.token);
        let preview = workspace.thumbnail(&item);
        CardView::Finished(item, preview, asset)
      },
      card => card,
    })
    .collect()
}

enum CardView {
  Pending(PendingJob),
  Failed(FailedJob),
  Finished(FeedItem, Thumbnail, Option<&'static str>),
}

fn card_view(id: GalleryId, card: &CardView, width: f32) -> Node {
  let mut surface = column()
    .w(Length::px(width))
    .h(Length::px(t::GALLERY_CARD_H))
    .gap(t::XS)
    .bg(t::PANEL)
    .border(t::LINE_W, t::LINE);
  match card {
    CardView::Pending(job) => {
      let (progress, remaining) = pending_status(job, chrono::Utc::now().timestamp());
      surface = surface
        .key(format!("pending/{}", job.job_token))
        .padding(t::MD)
        .justify_center()
        .child(ui::hud("Generating", t::ACCENT_INK))
        .child(card_label(&job.prompt, t::INK))
        .child(ui::body(format!("{progress}% · {remaining}"), t::MUTED))
        .child(
          canvas()
            .size(width - t::MD * 2.0, t::XS)
            .accessible_label(format!("Progress {progress}%"))
            .paint(move |painter, rect, theme| {
              use acme_ui::painter_bridge::theme_color;
              painter.fill_rect(rect, theme_color(theme.colors.secondary));
              let filled = acme_core::Rect::new(
                rect.origin.x.get(),
                rect.origin.y.get(),
                rect.size.width.get() * f32::from(progress) / 100.0,
                rect.size.height.get(),
              );
              painter.fill_rect(filled, theme_color(t::ACCENT));
            })
            .build(),
        );
    },
    CardView::Failed(job) => {
      surface = surface
        .key(format!("failed/{}", job.job_token))
        .padding(t::MD)
        .child(ui::hud("Failed", t::BAD))
        .child(
          label_builder(job.message.as_deref().unwrap_or(&job.reason))
            .font_size(t::BODY_SIZE)
            .color(t::INK)
            .wrap(LabelWrap::Word)
            .max_h(Length::px(t::FIELD_HEIGHT))
            .build(),
        )
        .child(card_label(&job.prompt, t::MUTED))
        .child(row().flex_1())
        .child(
          ui::control("dismiss-failed", "Dismiss failure")
            .w(Length::px(t::GALLERY_ACTION_W))
            .on_click(Action::DismissJob(id, job.job_token.clone())),
        );
    },
    CardView::Finished(item, preview, asset) => {
      let name = item.title.as_deref().or(*asset).unwrap_or_else(|| title(item));
      surface = surface
        .key(format!("media/{}", item.token))
        .child(preview_node(
          preview,
          width,
          t::GALLERY_PREVIEW_H,
          item.kind,
          name,
          Some(Action::OpenMedia(id, item.token.clone())),
        ))
        .child(column().px(t::SM).child(card_label(name, t::INK)))
        .child(
          column().px(t::SM).child(
            label_builder(
              match (asset, preview) {
                (Some(label), _) => (*label).to_owned(),
                (None, Thumbnail::Ready(_)) => item.kind.label().to_owned(),
                _ => format!("{} · {}", item.kind.label(), preview_status(preview, item.kind)),
              }
              .to_uppercase(),
            )
            .font_size(t::HUD_SIZE)
            .color(t::MUTED)
            .truncate(true)
            .build(),
          ),
        );
    },
  }
  surface.build()
}

pub(crate) fn preview_node(
  thumbnail: &Thumbnail,
  width: f32,
  height: f32,
  kind: MediaKind,
  label: &str,
  maybe_action: Option<Action>,
) -> Node {
  let mut preview = canvas().key("media-preview").size(width, height);
  if let Some(action) = maybe_action {
    preview = preview.accessible_label(format!("Open {label}")).on_click(action);
  } else if !matches!(thumbnail, Thumbnail::Ready(_)) {
    return column()
      .key("preview-placeholder")
      .size(width, height)
      .items_center()
      .justify_center()
      .bg(t::SUNKEN)
      .child(ui::body(preview_status(thumbnail, kind), t::MUTED))
      .build();
  } else {
    preview = preview.accessible_label(label);
  }
  let image = match thumbnail {
    Thumbnail::Ready(image) => Some(image.clone()),
    _ => None,
  };
  preview
    .paint(move |painter, rect, theme| {
      painter.fill_rect(rect, acme_ui::painter_bridge::theme_color(theme.colors.muted));
      if let Some(image) = &image {
        painter.image(rect, image.clone());
      } else if kind == MediaKind::Audio {
        let x = rect.origin.x.get() + rect.size.width.get() * 0.5;
        let y = rect.origin.y.get() + rect.size.height.get() * 0.5;
        let ink = acme_ui::painter_bridge::theme_color(theme.colors.muted_foreground);
        for (i, height) in t::WAVEFORM_HEIGHTS.into_iter().enumerate() {
          let left = x + (i as f32 - 2.0) * t::SM - t::LINE_W;
          painter.rounded_rect(acme_core::Rect::new(left, y - height * 0.5, t::FOCUS_W, height), t::LINE_W, ink);
        }
      }
    })
    .build()
}

fn preview_status(thumbnail: &Thumbnail, kind: MediaKind) -> &'static str {
  match (thumbnail, kind) {
    (Thumbnail::Loading, _) => "Loading preview…",
    (_, MediaKind::Audio) => "No artwork",
    _ => "Preview unavailable",
  }
}

pub(crate) fn title(item: &FeedItem) -> &str {
  item.title.as_deref().unwrap_or(match item.kind {
    MediaKind::Image => "Untitled image",
    MediaKind::Video => "Untitled video",
    MediaKind::Audio => "Untitled audio",
  })
}

fn card_label(text: &str, color: acme_theme::ThemeColor) -> Node {
  label_builder(text)
    .font_size(t::BODY_SIZE)
    .color(color)
    .truncate(true)
    .wrap(LabelWrap::None)
    .build()
}

fn empty(workspace: &Workspace, id: GalleryId, width: f32, height: f32) -> Node {
  let signed_in = matches!(workspace.account, Account::SignedIn(_));
  let (title, message) = match id {
    GalleryId::Create(media) => (
      format!("Create {}", media.label()),
      match workspace.account {
        Account::Checking => "Checking your ArtCraft session…",
        _ if workspace.is_mock() => "Generation is simulated.",
        _ if workspace.gallery(id).store.loading => "Loading your generation history…",
        _ if signed_in => "New generations appear here.",
        _ => "You can prepare a draft while signed out.",
      },
    ),
    GalleryId::Library => (
      "Library".into(),
      match workspace.account {
        Account::Checking => "Checking your ArtCraft session…",
        _ if workspace.gallery(id).store.loading => "Loading your library…",
        _ if signed_in || workspace.is_mock() => "Your library is empty.",
        _ => "Sign in to see your generated images, videos and audio.",
      },
    ),
  };
  let body = column().key("empty-gallery").flex_1().items_center().justify_center();
  if height < t::GALLERY_MIN_HEIGHT {
    return body.child(ui::body(message, t::MUTED)).build();
  }
  let mut splash = shell::splash(width).child(ui::display(&title)).child(ui::body(message, t::MUTED));
  if id == GalleryId::Library && matches!(workspace.account, Account::SignedOut) && !workspace.is_mock() {
    splash = splash.child(
      row().child(
        ui::control("library-sign-in", "Sign in")
          .w(Length::px(t::GALLERY_ACTION_W))
          .primary()
          .on_click(Action::SignIn),
      ),
    );
  }
  body.child(splash).build()
}
