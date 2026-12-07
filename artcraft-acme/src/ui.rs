//! Shared ArtCraft controls for the AcmeUI widget tree.

pub(crate) mod icons;
pub(crate) mod text;

use acme_layout::Length;
use acme_style::{FontWeight, Styled, TextAlign};
use acme_theme::ThemeColor;
use acme_ui::{Button, ButtonVariant, LabelWrap, LivePoliteness, WidgetNode, button, column, label_builder, row};

use crate::shell::Action;
use crate::theme as t;

pub(crate) type Node = WidgetNode<Action>;

pub(crate) struct Toast {
  pub text: String,
  pub error: bool,
}

pub(crate) fn control(key: impl Into<String>, title: impl Into<String>) -> Button<Action> {
  button(key.into(), title)
    .h(Length::px(t::CONTROL_H))
    .rounded(t::CONTROL_RADIUS)
    .border(t::LINE_W, t::CONTROL_EDGE)
    .font_size(t::BODY_SIZE)
}

pub(crate) fn icon_control(key: &str, title: &str, icon: &str) -> Button<Action> {
  control(format!("icon/{key}"), title)
    .size(acme_ui::ButtonSize::Small)
    .w(Length::px(t::ICON_BUTTON))
    .h(Length::px(t::ICON_BUTTON))
    .variant(ButtonVariant::Subtle)
    .border_width(0.0)
    .leading_icon(icon)
}

pub(crate) fn body(text: impl Into<String>, color: ThemeColor) -> Node {
  label_builder(text).font_size(t::BODY_SIZE).wrap(LabelWrap::Word).color(color).build()
}

pub(crate) fn hud(text: &str, color: ThemeColor) -> Node {
  label_builder(text.to_uppercase()).font_size(t::HUD_SIZE).color(color).build()
}

pub(crate) fn display(text: &str) -> Node {
  label_builder(text)
    .font_size(t::DISPLAY_SIZE)
    .font_weight(FontWeight::SemiBold)
    .color(t::INK)
    .build()
}

pub(crate) fn toast(toast: &Toast) -> Node {
  let color = if toast.error { t::BAD } else { t::ACCENT_INK };
  let live = if toast.error { LivePoliteness::Assertive } else { LivePoliteness::Polite };
  row()
    .key("toast")
    .w(Length::px(t::TOAST_WIDTH))
    .items_center()
    .gap(t::SM)
    .padding(t::MD)
    .bg(t::CONTROLS)
    .rounded(t::CONTROL_RADIUS)
    .border(t::LINE_W, t::LINE)
    .child(
      column()
        .flex_1()
        .gap(t::XS)
        .child(hud(if toast.error { "Error" } else { "ArtCraft" }, color))
        .child(
          label_builder(&toast.text)
            .font_size(t::BODY_SIZE)
            .wrap(LabelWrap::Word)
            .max_h(Length::px(t::FIELD_HEIGHT))
            .live(live)
            .build(),
        ),
    )
    .child(icon_control("dismiss-toast", "Dismiss notification", "close").on_click(Action::DismissToast))
    .build()
}

pub(crate) fn nav_control(key: String, title: &str, icon: &str) -> Button<Action> {
  control(key, title)
    .full_width(true)
    .h(Length::px(t::NAV_HEIGHT))
    .border_width(0.0)
    .variant(ButtonVariant::Subtle)
    .text_align(TextAlign::Left)
    .text_color(t::SIDEBAR_INK)
    .leading_icon(icon)
}
