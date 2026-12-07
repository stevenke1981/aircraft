//! Account dialogs and the media lightbox.

use acme_layout::Length;
use acme_style::{FontWeight, Styled};
use acme_ui::{ButtonVariant, LabelWrap, LivePoliteness, column, label_builder, row, text_input};
use artcraft_core::feed::types::{FeedItem, MediaKind};

use crate::gallery;
use crate::shell::Action;
use crate::theme as t;
use crate::ui::{self, Node, Toast};
use crate::workspace::{Account, GalleryId, LoginStatus, Workspace, is_http_url};

pub(crate) enum Overlay {
  SignIn,
  Account,
  Media { gallery: GalleryId, token: String, confirm_delete: bool },
}

impl Overlay {
  pub fn name(&self) -> &'static str {
    match self {
      Self::SignIn => "Sign in to ArtCraft",
      Self::Account => "ArtCraft account",
      Self::Media { confirm_delete: true, .. } => "Delete this file?",
      Self::Media { .. } => "Media preview",
    }
  }

  pub fn view(
    &self,
    workspace: &mut Workspace,
    width: f32,
    height: f32,
    username: &str,
    notice: Option<&Toast>,
  ) -> Node {
    let (panel_width, content) = match self {
      Self::SignIn => (t::AUTH_WIDTH, sign_in(workspace, username)),
      Self::Account => (t::AUTH_WIDTH, account(workspace)),
      Self::Media { gallery, token, confirm_delete: true } => (t::AUTH_WIDTH, confirm(workspace, *gallery, token)),
      Self::Media { gallery, token, .. } => {
        let panel_width = (width - t::SPLASH_PAD * 2.0).min(t::LIGHTBOX_WIDTH);
        (panel_width, lightbox(workspace, *gallery, token, panel_width, height))
      },
    };
    let mut dialog = column()
      .key("dialog")
      .w(Length::px(panel_width))
      .bg(t::PANEL)
      .border(t::LINE_W, t::CONTROL_EDGE)
      .rounded(t::PANEL_RADIUS)
      .padding(t::XXL)
      .gap(t::LG)
      .child(
        row()
          .key("dialog-header")
          .items_center()
          .gap(t::MD)
          .child(
            label_builder(self.name())
              .font_size(t::DIALOG_HEADING)
              .font_weight(FontWeight::SemiBold)
              .color(t::INK)
              .build(),
          )
          .child(row().flex_1())
          .child(ui::icon_control("dialog-close", "Close dialog", "close").on_click(Action::CloseOverlay)),
      )
      .child(content);
    if let Some(toast) = notice {
      dialog = dialog.child(ui::toast(toast));
    }
    column()
      .key("dialog-stage")
      .flex_1()
      .items_center()
      .justify_center()
      .bg(t::BG)
      .child(dialog)
      .build()
  }
}

fn sign_in(workspace: &Workspace, username: &str) -> Node {
  let busy = workspace.login.busy() || matches!(workspace.account, Account::Checking);
  let mut form = column()
    .key("sign-in-form")
    .gap(t::MD)
    .child(ui::body("Sign in to generate and open your library.", t::MUTED))
    .child(
      ui::control("browser-sign-in", "Sign in with browser")
        .full_width(true)
        .leading_icon("external")
        .primary()
        .disabled(busy)
        .on_click(Action::SignInBrowser),
    );
  if let LoginStatus::Browser(approval) = &workspace.login {
    let mut device = column()
      .key("device-approval")
      .bg(t::SUNKEN)
      .padding(t::MD)
      .gap(t::SM)
      .child(status("Waiting for browser approval…", false))
      .child(ui::body("Sign-in continues if you close this dialog.", t::MUTED));
    if let Some(approval) = approval {
      device = device
        .child(ui::body("Enter this code if the browser asks for it.", t::MUTED))
        .child(label_builder(&approval.code).font_size(t::DIALOG_HEADING).color(t::INK).build())
        .child(
          row()
            .gap(t::SM)
            .child(
              ui::control("open-approval", "Open approval page")
                .w(Length::px(t::GENERATE_LIVE_W))
                .disabled(!is_http_url(&approval.url))
                .on_click(Action::OpenApproval),
            )
            .child(
              ui::control("copy-code", "Copy code")
                .w(Length::px(t::GALLERY_ACTION_W))
                .on_click(Action::CopyApproval),
            ),
        );
    }
    return form.child(device).build();
  }
  form = form.child(
    column()
      .key("password-form")
      .gap(t::SM)
      .pt(t::XS)
      .child(ui::hud("Username or email", t::INK))
      .child(
        text_input("username")
          .label("Username or email")
          .value(username)
          .h(Length::px(t::FIELD_HEIGHT))
          .disabled(busy)
          .on_change(Action::EditUsername),
      )
      .child(ui::hud("Password", t::INK))
      .child(
        text_input("password")
          .label("Password")
          .password(true)
          .h(Length::px(t::FIELD_HEIGHT))
          .disabled(busy)
          .on_change(Action::EditPassword),
      )
      .child(
        ui::control("password-sign-in", "Sign in with password")
          .full_width(true)
          .disabled(busy)
          .on_click(Action::SubmitPassword),
      ),
  );
  let message = match &workspace.login {
    LoginStatus::Failed(message) => Some((message.as_str(), true)),
    LoginStatus::Password => Some(("Signing in…", false)),
    _ if matches!(workspace.account, Account::Checking) => Some(("Checking your existing session…", false)),
    _ if workspace.is_mock() => Some(("Mock mode · Credentials stay on this device.", false)),
    _ => None,
  };
  if let Some((message, error)) = message {
    form = form.child(status(message, error));
  }
  form.build()
}

fn account(workspace: &Workspace) -> Node {
  let Account::SignedIn(user) = &workspace.account else {
    return status("Your ArtCraft session is unavailable.", true);
  };
  let credits = workspace
    .maybe_credits
    .map_or_else(|| "Credit balance unavailable".into(), |n| format!("{n} credits"));
  column()
    .key("account-details")
    .gap(t::SM)
    .child(ui::body(if user.display_name.is_empty() { &user.username } else { &user.display_name }, t::INK))
    .child(ui::body(&user.username, t::MUTED))
    .child(ui::body(credits, t::ACCENT_INK))
    .build()
}

fn lightbox(workspace: &mut Workspace, id: GalleryId, token: &str, width: f32, height: f32) -> Node {
  let Some(item) = workspace.item(id, token).cloned() else {
    return status("This file is unavailable.", true);
  };
  let tokens = workspace.gallery(id).store.ordered_tokens();
  let index = tokens.iter().position(|value| value == token).unwrap_or(0);
  let inner = width - 2.0 * (t::XXL + t::LINE_W);
  let preview_width = inner - t::LIGHTBOX_INFO_WIDTH - t::LG;
  let preview_height = (height * 0.48).clamp(t::LIGHTBOX_MIN_IMAGE_H, t::LIGHTBOX_IMAGE_H);
  let thumbnail = workspace.thumbnail(&item);
  let asset = workspace.asset_kind(token);
  let title = item.title.as_deref().or(asset).unwrap_or_else(|| gallery::title(&item));
  let summary = match (asset, item.kind, item.duration_secs) {
    (Some(label), _, _) => label.to_owned(),
    (_, MediaKind::Audio | MediaKind::Video, Some(seconds)) => format!("{} · {seconds:.1}s", item.kind.label()),
    _ => item.kind.label().to_owned(),
  };
  let mut info = column()
    .key("file-info")
    .w(Length::px(t::LIGHTBOX_INFO_WIDTH))
    .gap(t::SM)
    .child(ui::hud(&summary, t::ACCENT_INK))
    .child(
      label_builder(title)
        .font_size(t::TEXT_SIZE)
        .font_weight(FontWeight::SemiBold)
        .color(t::INK)
        .wrap(LabelWrap::Word)
        .max_h(Length::px(t::FIELD_HEIGHT))
        .live(LivePoliteness::Polite)
        .build(),
    );
  if let Some(model) = &item.model_id {
    info = info.child(ui::body(model, t::MUTED));
  }
  let maybe_prompt = workspace.prompt(&item);
  info = info.child(ui::hud("Prompt", t::MUTED)).child(
    label_builder(maybe_prompt.unwrap_or_else(|| workspace.prompt_status(&item)))
      .font_size(t::BODY_SIZE)
      .color(t::INK)
      .wrap(LabelWrap::Word)
      .live(LivePoliteness::Polite)
      .max_h(Length::px(t::LIGHTBOX_PROMPT_H))
      .build(),
  );
  if item.kind != MediaKind::Image {
    info = info.child(ui::body("Playback unavailable.", t::MUTED));
  }
  if let Some(reason) = workspace.download_status(&item) {
    info = info.child(status(reason, false));
  }
  let download = ui::control("download-media", "Download")
    .w(Length::px(t::GALLERY_ACTION_W))
    .disabled(!workspace.can_download(&item))
    .on_click(Action::Download);
  let extra = if asset.is_some() {
    ui::control("open-original", "Open in browser")
      .w(Length::px(t::GENERATE_LIVE_W))
      .disabled(!is_http_url(&item.full_url))
      .on_click(Action::OpenAsset)
  } else {
    ui::control("copy-prompt", "Copy prompt")
      .w(Length::px(t::GALLERY_ACTION_W))
      .disabled(maybe_prompt.is_none())
      .on_click(Action::CopyPrompt)
  };
  let buttons = row()
    .key("file-actions")
    .items_center()
    .gap(t::SM)
    .child(
      ui::control("previous-media", "Previous")
        .w(Length::px(t::LIGHTBOX_NAV_W))
        .disabled(index == 0)
        .on_click(Action::StepMedia(true)),
    )
    .child(ui::hud(&format!("{} / {}", index + 1, tokens.len()), t::MUTED))
    .child(
      ui::control("next-media", "Next")
        .w(Length::px(t::LIGHTBOX_NAV_W))
        .disabled(index + 1 >= tokens.len())
        .on_click(Action::StepMedia(false)),
    )
    .child(row().flex_1())
    .child(extra)
    .child(download)
    .child(
      ui::control("ask-delete", "Delete…")
        .w(Length::px(t::LIGHTBOX_NAV_W))
        .disabled(workspace.deleting())
        .on_click(Action::ConfirmDelete),
    );
  column()
    .key("lightbox")
    .gap(t::LG)
    .child(
      row()
        .key("lightbox-main")
        .gap(t::LG)
        .child(gallery::preview_node(&thumbnail, preview_width, preview_height, item.kind, title, None))
        .child(info),
    )
    .child(buttons)
    .build()
}

fn confirm(workspace: &Workspace, id: GalleryId, token: &str) -> Node {
  let name = workspace.item(id, token).map_or("This file", gallery::title);
  let deleting = workspace.deleting();
  let detail = if deleting {
    "Deleting file…"
  } else if workspace.is_mock() {
    "This removes the sample from the mock library."
  } else {
    "This removes the file from your ArtCraft library."
  };
  column()
    .key("confirm-delete")
    .gap(t::MD)
    .child(ui::body(name, t::INK))
    .child(status(detail, false))
    .child(
      row()
        .key("delete-actions")
        .justify_end()
        .gap(t::SM)
        .child(
          ui::control("cancel-delete", "Cancel")
            .w(Length::px(t::LIGHTBOX_NAV_W))
            .on_click(Action::CancelDelete),
        )
        .child(
          ui::control("delete-file", "Delete file")
            .w(Length::px(t::GALLERY_ACTION_W))
            .variant(ButtonVariant::Danger)
            .disabled(deleting)
            .on_click(Action::DeleteMedia),
        ),
    )
    .build()
}

pub(crate) fn download_name(item: &FeedItem) -> String {
  let fallback = match item.kind {
    MediaKind::Image => "image",
    MediaKind::Video => "video",
    MediaKind::Audio => "audio",
  };
  let extension = url::Url::parse(&item.full_url).ok().and_then(|url| {
    let name = url.path_segments()?.next_back()?;
    let (_, extension) = name.rsplit_once('.')?;
    (extension.len() <= 8 && !extension.is_empty() && extension.bytes().all(|byte| byte.is_ascii_alphanumeric()))
      .then(|| extension.to_owned())
  });
  extension.map_or_else(|| fallback.to_owned(), |extension| format!("artcraft-{fallback}.{extension}"))
}

fn status(message: &str, error: bool) -> Node {
  label_builder(message)
    .font_size(t::BODY_SIZE)
    .wrap(LabelWrap::Word)
    .color(if error { t::BAD } else { t::MUTED })
    .live(if error { LivePoliteness::Assertive } else { LivePoliteness::Polite })
    .build()
}
