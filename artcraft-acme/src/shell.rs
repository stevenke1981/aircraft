//! Window chrome, navigation, breadcrumbs and empty pages.

use acme_layout::Length;
use acme_style::{Styled, TextAlign};
use acme_ui::{ButtonVariant, LabelWrap, column, label_builder, row};

use crate::prompt_box;
use crate::theme as t;
use crate::ui::{self, Node, Toast};
use crate::view_model::{CreationViewModel, Media, Picker};

const CREATE: [Page; 5] = [
  Page::Create(Media::Image),
  Page::Create(Media::Video),
  Page::Create(Media::Audio),
  Page::Object,
  Page::World,
];
const STUDIO: [Page; 5] = [Page::EditImage, Page::Stage, Page::EditVideo, Page::RemoveBackground, Page::ExtractFrame];
const RESOURCES: [Resource; 3] = [Resource::Tutorials, Resource::Discord, Resource::GitHub];

pub(crate) struct Shell<'a> {
  pub page: Page,
  pub sidebar: bool,
  pub maximized: bool,
  pub maybe_picker: Option<Picker>,
  pub maybe_toast: Option<&'a Toast>,
  pub model: &'a dyn CreationViewModel,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Page {
  Home,
  Create(Media),
  Object,
  World,
  EditImage,
  Stage,
  EditVideo,
  RemoveBackground,
  ExtractFrame,
  Library,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum Action {
  Navigate(Page),
  ToggleSidebar,
  Minimize,
  Maximize,
  Close,
  SignIn,
  Resource(Resource),
  OpenWebTool(Page),
  EditPrompt,
  TogglePicker(Picker),
  Choose(Picker, String),
  Generate,
  DismissToast,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Resource {
  Tutorials,
  Discord,
  GitHub,
}

impl Shell<'_> {
  pub fn view(&self, width: f32, height: f32) -> Node {
    let sidebar_width = if self.sidebar { t::SIDEBAR_WIDTH } else { t::SM };
    let content_width = width - sidebar_width - t::SM;
    let mut main = row().key("main").flex_1().mr(t::SM).mb(t::SM);
    if self.sidebar {
      main = main.child(self.sidebar_view());
    } else {
      main = main.child(column().key("sidebar-gap").w(Length::px(t::SM)));
    }
    let mut panel = column()
      .key("content")
      .w(Length::px(content_width))
      .flex_1()
      .bg(t::BG)
      .rounded(t::PANEL_RADIUS)
      .border(t::LINE_W, t::LINE)
      .child(header(self.page));
    if let Some(toast) = self.maybe_toast {
      panel = panel.child(row().key("notifications").justify_end().px(t::XL).pt(t::SM).child(ui::toast(toast)));
    }
    let body = match self.page {
      Page::Create(media) => prompt_box::view(media, self.model, self.maybe_picker, content_width, height),
      Page::Home => home(content_width),
      Page::Library => placeholder(
        "Library",
        "Library and generation history are unavailable in this offline preview.",
        None,
        content_width,
      ),
      page => placeholder(
        page.label(),
        "This tool is outside the offline preview. Open it in the ArtCraft web app.",
        Some(page),
        content_width,
      ),
    };
    column()
      .key("artcraft")
      .size(width, height)
      .bg(t::CHROME)
      .child(self.title_bar())
      .child(main.child(panel.child(body)))
      .build()
  }

  fn title_bar(&self) -> Node {
    let caption = |key, title, icon| {
      ui::icon_control(key, title, icon)
        .w(Length::px(t::CAPTION_W))
        .h(Length::px(t::TITLEBAR_HEIGHT))
        .rounded_none()
    };
    row()
      .key("titlebar")
      .h(Length::px(t::TITLEBAR_HEIGHT))
      .items_center()
      .pl(t::SM)
      .child(ui::icon_control("home", "Home", "artcraft").on_click(Action::Navigate(Page::Home)))
      .child(
        ui::icon_control("sidebar", "Toggle sidebar", "sidebar")
          .with_accessibility_toggled(self.sidebar)
          .on_click(Action::ToggleSidebar),
      )
      .child(row().key("window-drag").flex_1().h(Length::px(t::TITLEBAR_HEIGHT)))
      .child(
        ui::control("account", "Sign in")
          .w(Length::px(t::PICKER_WIDTH))
          .h(Length::px(t::ICON_BUTTON))
          .variant(ButtonVariant::Subtle)
          .border_width(0.0)
          .leading_icon("user")
          .on_click(Action::SignIn),
      )
      .child(caption("minimize", "Minimize window", "minimize").on_click(Action::Minimize))
      .child(if self.maximized {
        caption("maximize", "Restore window", "restore").on_click(Action::Maximize)
      } else {
        caption("maximize", "Maximize window", "maximize").on_click(Action::Maximize)
      })
      .child(caption("close", "Close window", "close").on_click(Action::Close))
      .build()
  }

  fn sidebar_view(&self) -> Node {
    let mut sidebar = column().key("sidebar").w(Length::px(t::SIDEBAR_WIDTH)).px(t::MD).pb(t::SM);
    sidebar = sidebar.child(self.nav(Page::Home));
    for (label, pages) in
      [("Create", CREATE.as_slice()), ("Studio", STUDIO.as_slice()), ("Assets", &[Page::Library][..])]
    {
      sidebar = sidebar.child(row().key(label).pt(t::XS).pl(t::SM).child(ui::hud(label, t::SIDEBAR_INK)));
      for &page in pages {
        sidebar = sidebar.child(self.nav(page));
      }
    }
    sidebar = sidebar.child(row().key("resources").pt(t::XS).pl(t::SM).child(ui::hud("Resources", t::SIDEBAR_INK)));
    for resource in RESOURCES {
      sidebar = sidebar.child(
        ui::nav_control(format!("resource/{}", resource.label()), resource.label(), resource.icon())
          .h(Length::px(t::XXL))
          .trailing_icon("external")
          .on_click(Action::Resource(resource)),
      );
    }
    sidebar
      .child(column().key("sidebar-space").flex_1())
      .child(
        ui::control("sidebar-sign-in", "Sign in")
          .full_width(true)
          .h(Length::px(t::TITLEBAR_HEIGHT))
          .primary()
          .leading_icon("login")
          .on_click(Action::SignIn),
      )
      .build()
  }

  fn nav(&self, page: Page) -> Node {
    let state = if page.is_placeholder() { "soon/" } else { "" };
    ui::nav_control(format!("nav/{state}{}", page.slug()), page.label(), page.icon())
      .selected(self.page == page)
      .on_click(Action::Navigate(page))
  }
}

impl Page {
  pub fn from_slug(slug: &str) -> Option<Self> {
    match slug {
      "image" => Some(Self::Create(Media::Image)),
      "video" => Some(Self::Create(Media::Video)),
      "audio" => Some(Self::Create(Media::Audio)),
      _ => [Self::Home, Self::Library].into_iter().chain(CREATE).chain(STUDIO).find(|page| page.slug() == slug),
    }
  }

  pub fn slug(self) -> &'static str {
    match self {
      Self::Home => "home",
      Self::Create(Media::Image) => "create-image",
      Self::Create(Media::Video) => "create-video",
      Self::Create(Media::Audio) => "create-audio",
      Self::Object => "create-object",
      Self::World => "create-world",
      Self::EditImage => "edit-image",
      Self::Stage => "stage",
      Self::EditVideo => "video-editor",
      Self::RemoveBackground => "remove-background",
      Self::ExtractFrame => "frame-extractor",
      Self::Library => "library",
    }
  }

  pub fn label(self) -> &'static str {
    match self {
      Self::Home => "Home",
      Self::Create(media) => media.label(),
      Self::Object => "3D Object",
      Self::World => "3D World",
      Self::EditImage => "Edit Image",
      Self::Stage => "3D Stage",
      Self::EditVideo => "Edit Video",
      Self::RemoveBackground => "BG Remove",
      Self::ExtractFrame => "Frame Extract",
      Self::Library => "Library",
    }
  }

  pub fn is_placeholder(self) -> bool {
    !matches!(self, Self::Home | Self::Create(_) | Self::Library)
  }

  pub fn web_url(self) -> &'static str {
    match self {
      Self::Object => "https://app.getartcraft.com/create-object",
      Self::World => "https://app.getartcraft.com/create-world",
      Self::EditImage => "https://app.getartcraft.com/pagedraw",
      Self::Stage => "https://app.getartcraft.com/pagescene",
      Self::EditVideo => "https://app.getartcraft.com/video-editor",
      Self::RemoveBackground => "https://app.getartcraft.com/create-vfx",
      Self::ExtractFrame => "https://app.getartcraft.com/frame-extractor",
      _ => "https://app.getartcraft.com",
    }
  }

  fn icon(self) -> &'static str {
    match self {
      Self::Home => "home",
      Self::Create(Media::Image) => "image",
      Self::Create(Media::Video) => "video",
      Self::Create(Media::Audio) => "music",
      Self::Object | Self::Stage => "box",
      Self::World => "globe",
      Self::EditImage => "pencil",
      Self::EditVideo | Self::ExtractFrame => "film",
      Self::RemoveBackground => "wand",
      Self::Library => "library",
    }
  }

  fn section(self) -> &'static str {
    match self {
      Self::Home => "ArtCraft",
      Self::Create(_) | Self::Object | Self::World => "Create",
      Self::Library => "Assets",
      _ => "Studio",
    }
  }
}

impl Resource {
  pub fn url(self) -> &'static str {
    match self {
      Self::Tutorials => "https://www.youtube.com/@OfficialArtCraftStudios",
      Self::Discord => "https://discord.gg/artcraft",
      Self::GitHub => "https://github.com/storytold/artcraft",
    }
  }

  fn label(self) -> &'static str {
    match self {
      Self::Tutorials => "Tutorials",
      Self::Discord => "Discord",
      Self::GitHub => "GitHub",
    }
  }

  fn icon(self) -> &'static str {
    match self {
      Self::Tutorials => "play",
      Self::Discord => "globe",
      Self::GitHub => "external",
    }
  }
}

fn header(page: Page) -> Node {
  let mut header = row()
    .key("page-header")
    .h(Length::px(t::HEADER_HEIGHT))
    .items_center()
    .px(t::XL)
    .gap(t::SM)
    .child(ui::hud(page.section(), t::MUTED))
    .child(ui::hud("›", t::MUTED))
    .child(row().key("breadcrumb-page").bg(t::INK).px(t::SM).py(t::XS).child(ui::hud(page.label(), t::BG)));
  if matches!(page, Page::Create(_) | Page::Library) {
    header = header.child(row().key("header-space").flex_1());
    let feed_button = |key, name, icon| {
      ui::icon_control(key, name, icon)
        .w(Length::px(t::HEADER_BUTTON))
        .h(Length::px(t::HEADER_BUTTON))
        .disabled(true)
        .on_click(Action::DismissToast)
    };
    header = header.child(
      row()
        .key("feed-selection")
        .bg(t::WASH)
        .border(t::LINE_W, t::LINE)
        .rounded(t::CONTROL_RADIUS)
        .padding(t::XS)
        .child(feed_button("select", "Select items (history unavailable)", "select")),
    );
    if matches!(page, Page::Create(Media::Video) | Page::Library) {
      header = header.child(
        row()
          .key("feed-autoplay")
          .bg(t::WASH)
          .border(t::LINE_W, t::LINE)
          .rounded(t::CONTROL_RADIUS)
          .padding(t::XS)
          .child(feed_button("play", "Play video previews (history unavailable)", "play"))
          .child(feed_button("stills", "Still thumbnails (history unavailable)", "image")),
      );
    }
    header = header.child(
      row()
        .key("feed-mode")
        .bg(t::WASH)
        .border(t::LINE_W, t::LINE)
        .rounded(t::CONTROL_RADIUS)
        .padding(t::XS)
        .child(feed_button("grid", "Grid view (history unavailable)", "grid"))
        .child(feed_button("list", "List view (history unavailable)", "list")),
    );
  }
  column()
    .key("header")
    .bg(t::PANEL)
    .child(header)
    .child(row().key("header-hairline").h(Length::px(t::LINE_W)).bg(t::LINE))
    .build()
}

fn home(width: f32) -> Node {
  let intro_width = (width - t::SPLASH_PAD * 2.0).min(t::SPLASH_WIDTH);
  let card_width = ((intro_width - 2.0 * t::LG) / 3.0).min(t::HOME_CARD_W);
  let mut cards = row().key("home-cards").gap(t::LG);
  for (media, detail) in [
    (Media::Image, "Start an image from a prompt."),
    (Media::Video, "Describe a scene in motion."),
    (Media::Audio, "Describe music or a sound."),
  ] {
    let page = Page::Create(media);
    cards = cards.child(
      column()
        .key(page.slug())
        .w(Length::px(card_width))
        .h(Length::px(t::HOME_CARD_H))
        .padding(t::LG)
        .gap(t::SM)
        .border(t::LINE_W, t::LINE)
        .bg(t::WASH)
        .child(
          ui::control(format!("home/{}", page.slug()), format!("Create {}", media.label()))
            .full_width(true)
            .variant(ButtonVariant::Subtle)
            .border_width(0.0)
            .text_align(TextAlign::Left)
            .leading_icon(page.icon())
            .on_click(Action::Navigate(page)),
        )
        .child(
          label_builder(detail)
            .font_size(t::BODY_SIZE)
            .color(t::MUTED)
            .wrap(LabelWrap::Word)
            .min_h(Length::px((t::BODY_SIZE * t::LINE_HEIGHT * 2.0).ceil()))
            .build(),
        ),
    );
  }
  column()
    .key("home")
    .flex_1()
    .items_center()
    .pt(t::SPLASH_PAD)
    .child(
      column()
        .key("home-intro")
        .w(Length::px(intro_width))
        .gap(t::XXL)
        .child(ui::display("Capable tools for artists."))
        .child(ui::body("Try the image, video and audio creation tools in this offline preview.", t::MUTED))
        .child(cards),
    )
    .build()
}

fn placeholder(title: &str, description: &str, maybe_page: Option<Page>, width: f32) -> Node {
  let mut card = splash(width).child(ui::display(title)).child(ui::body(description, t::MUTED));
  if let Some(page) = maybe_page {
    card = card.child(
      row().child(
        ui::control("open-web-tool", "Open in web app")
          .w(Length::px(t::MODEL_WIDTH))
          .primary()
          .leading_icon("external")
          .on_click(Action::OpenWebTool(page)),
      ),
    );
  }
  column().key("placeholder").flex_1().items_center().justify_center().child(card).build()
}

pub(crate) fn splash(width: f32) -> acme_ui::ContainerBuilder<Action> {
  column()
    .key("splash")
    .w(Length::px((width - t::SPLASH_PAD * 2.0).min(t::SPLASH_WIDTH)))
    .min_h(Length::px(t::SPLASH_HEIGHT))
    .justify_center()
    .padding(t::SPLASH_PAD)
    .gap(t::SM)
    .border(t::LINE_W, t::LINE)
    .bg(t::WASH)
}

pub(crate) fn preview_message() -> Node {
  label_builder("Offline preview · Generation is simulated")
    .font_size(t::TEXT_SIZE)
    .wrap(LabelWrap::Word)
    .color(t::MUTED)
    .build()
}
