//! Window chrome, navigation, breadcrumbs and empty pages.

use acme_layout::Length;
use acme_style::{Styled, TextAlign};
use acme_ui::{ButtonVariant, LabelWrap, LivePoliteness, column, label_builder, row};

use crate::gallery;
use crate::local_media::{LocalAction, LocalMedia, Mode};
use crate::overlay::Overlay;
use crate::paint::{Mode as PaintMode, Paint, PaintAction};
use crate::prompt_box;
use crate::prompt_box::PickerMenu;
use crate::server_tools::{self, Setting, Tool};
use crate::theme as t;
use crate::ui::{self, Node, Toast};
use crate::view_model::{Media, Picker};
use crate::workspace::{Account, GalleryId, Workspace};

const CREATE: [Page; 5] = [
  Page::Create(Media::Image),
  Page::Create(Media::Video),
  Page::Create(Media::Audio),
  Page::Server(Tool::Object),
  Page::Server(Tool::World),
];
const STUDIO: [Page; 6] = [
  Page::EditImage,
  Page::Stage,
  Page::EditVideo,
  Page::Server(Tool::BackgroundRemoval),
  Page::ExtractFrame,
  Page::ToolIndex,
];
const RESOURCES: [Resource; 3] = [Resource::Tutorials, Resource::Discord, Resource::GitHub];

pub(crate) struct Shell<'a> {
  pub page: Page,
  pub sidebar: bool,
  pub maximized: bool,
  pub maybe_picker: Option<PickerMenu>,
  pub maybe_toast: Option<&'a Toast>,
  pub maybe_overlay: Option<&'a Overlay>,
  pub username: &'a str,
  pub local_media: &'a LocalMedia,
  pub paint: &'a Paint,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Page {
  Home,
  Create(Media),
  Server(Tool),
  ToolIndex,
  Draw,
  EditImage,
  Stage,
  EditVideo,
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
  EditUsername,
  EditPassword,
  SignInBrowser,
  SubmitPassword,
  OpenApproval,
  CopyApproval,
  CloseOverlay,
  TogglePicker(Picker),
  Choose(Picker, String),
  PickerOffset(usize),
  Generate,
  RetryModels(Media),
  RetryPrice(Media),
  ToolPick(Tool, bool),
  ToolSetting(Tool, Setting),
  ToolSubmit(Tool),
  ToolOpen(Tool, String),
  ToolDownload(Tool, String),
  OpenAsset,
  Local(LocalAction),
  Paint(PaintAction),
  GalleryOffset(GalleryId, usize),
  MoreMedia(GalleryId, usize),
  DismissJob(GalleryId, String),
  OpenMedia(GalleryId, String),
  StepMedia(bool),
  CopyPrompt,
  Download,
  ConfirmDelete,
  CancelDelete,
  DeleteMedia,
  DismissToast,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Resource {
  Tutorials,
  Discord,
  GitHub,
}

impl Shell<'_> {
  pub fn view(&self, workspace: &mut Workspace, width: f32, height: f32) -> Node {
    let title_bar = self.title_bar(workspace);
    let root = column().key("artcraft").size(width, height).bg(t::CHROME).child(title_bar);
    if let Some(overlay) = self.maybe_overlay {
      return root
        .child(overlay.view(workspace, width, height - t::TITLEBAR_HEIGHT, self.username, self.maybe_toast))
        .build();
    }
    let sidebar_width = if self.sidebar { t::SIDEBAR_WIDTH } else { t::SM };
    let content_width = width - sidebar_width - t::SM;
    let mut main = row().key("main").flex_1().mr(t::SM).mb(t::SM);
    if self.sidebar {
      main = main.child(self.sidebar_view(workspace, height));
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
      .child(header(self.page, workspace.is_mock()));
    if let Some(toast) = self.maybe_toast {
      panel = panel.child(row().key("notifications").justify_end().px(t::XL).pt(t::SM).child(ui::toast(toast)));
    }
    let toast_height = if self.maybe_toast.is_some() { t::TOAST_HEIGHT } else { 0.0 };
    let body_height = height - t::TITLEBAR_HEIGHT - t::HEADER_HEIGHT - toast_height - t::SM - t::LINE_W * 2.0;
    let body = match self.page {
      Page::Create(media) => prompt_box::view(media, workspace, self.maybe_picker, content_width, body_height),
      Page::Server(tool) => workspace.tool_view(tool, content_width, body_height),
      Page::ToolIndex => server_tools::view::index(content_width),
      Page::EditVideo => self.local_media.view(Mode::Editor, content_width, body_height),
      Page::ExtractFrame => self.local_media.view(Mode::Frames, content_width, body_height),
      Page::Draw | Page::EditImage => {
        let mode = if self.page == Page::Draw { PaintMode::Draw } else { PaintMode::Edit };
        self.paint.view(mode, workspace.canvas_cloud(), content_width, body_height)
      },
      Page::Home => home(content_width),
      Page::Library => gallery::view(workspace, GalleryId::Library, content_width, body_height),
      page => placeholder(page.label(), "This tool is available in the ArtCraft web app.", Some(page), content_width),
    };
    root.child(main.child(panel.child(body))).build()
  }

  fn title_bar(&self, workspace: &Workspace) -> Node {
    let caption = |key, title, icon| {
      ui::icon_control(key, title, icon)
        .w(Length::px(t::CAPTION_W))
        .h(Length::px(t::TITLEBAR_HEIGHT))
        .rounded_none()
    };
    let mut bar = row().key("titlebar").h(Length::px(t::TITLEBAR_HEIGHT)).items_center().pl(t::SM);
    if self.maybe_overlay.is_none() {
      bar = bar
        .child(ui::icon_control("home", "Home", "artcraft").on_click(Action::Navigate(Page::Home)))
        .child(
          ui::icon_control("sidebar", "Toggle sidebar", "sidebar")
            .with_accessibility_toggled(self.sidebar)
            .on_click(Action::ToggleSidebar),
        );
    }
    bar = bar.child(row().key("window-drag").flex_1().h(Length::px(t::TITLEBAR_HEIGHT)));
    if self.maybe_overlay.is_none() {
      let (name, width, checking) = match &workspace.account {
        Account::Checking => ("Checking session…", t::ACCOUNT_WIDTH, true),
        Account::SignedOut => ("Sign in", t::GALLERY_ACTION_W, false),
        Account::SignedIn(user) => {
          let credits = workspace
            .maybe_credits
            .map_or_else(|| "Credits unavailable".into(), |value| format!("{value} credits"));
          bar = bar.child(
            column().w(Length::px(t::CREDIT_WIDTH)).items_center().child(
              label_builder(credits)
                .font_size(t::BODY_SIZE)
                .color(t::ACCENT_INK)
                .truncate(true)
                .live(LivePoliteness::Polite)
                .build(),
            ),
          );
          let name = if !user.display_name.is_empty() {
            &user.display_name
          } else if !user.username.is_empty() {
            &user.username
          } else {
            "Account"
          };
          (name, t::ACCOUNT_WIDTH, false)
        },
      };
      bar = bar.child(
        ui::control("account", name)
          .w(Length::px(width))
          .h(Length::px(t::ICON_BUTTON))
          .variant(ButtonVariant::Subtle)
          .border_width(0.0)
          .leading_icon("user")
          .disabled(checking)
          .on_click(Action::SignIn),
      );
    }
    bar
      .child(caption("minimize", "Minimize window", "minimize").on_click(Action::Minimize))
      .child(if self.maximized {
        caption("maximize", "Restore window", "restore").on_click(Action::Maximize)
      } else {
        caption("maximize", "Maximize window", "maximize").on_click(Action::Maximize)
      })
      .child(caption("close", "Close window", "close").on_click(Action::Close))
      .build()
  }

  fn sidebar_view(&self, workspace: &Workspace, height: f32) -> Node {
    let height = if height < t::SIDEBAR_COMPACT_AT { t::NAV_COMPACT_HEIGHT } else { t::NAV_HEIGHT };
    let mut sidebar = column().key("sidebar").w(Length::px(t::SIDEBAR_WIDTH)).px(t::MD).pb(t::SM);
    sidebar = sidebar.child(self.nav(Page::Home, height));
    for (label, pages) in
      [("Create", CREATE.as_slice()), ("Studio", STUDIO.as_slice()), ("Assets", &[Page::Library][..])]
    {
      sidebar = sidebar.child(row().key(label).pt(t::XS).pl(t::SM).child(ui::hud(label, t::SIDEBAR_INK)));
      for &page in pages {
        sidebar = sidebar.child(self.nav(page, height));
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
    sidebar = sidebar.child(column().key("sidebar-space").flex_1());
    if matches!(workspace.account, Account::SignedOut) {
      sidebar = sidebar.child(
        ui::control("sidebar-sign-in", "Sign in")
          .full_width(true)
          .h(Length::px(t::TITLEBAR_HEIGHT))
          .primary()
          .leading_icon("login")
          .on_click(Action::SignIn),
      );
    }
    sidebar.build()
  }

  fn nav(&self, page: Page, height: f32) -> Node {
    let state = if page.is_placeholder() { "soon/" } else { "" };
    let label = match page {
      Page::Server(Tool::Object) => "3D Object",
      Page::Server(Tool::World) => "3D World",
      Page::Server(Tool::BackgroundRemoval) => "BG Remove",
      _ => page.label(),
    };
    let in_index = matches!(self.page, Page::Server(tool) if !CREATE.contains(&Page::Server(tool)) && !STUDIO.contains(&Page::Server(tool)));
    ui::nav_control(format!("nav/{state}{}", page.slug()), label, page.icon())
      .h(Length::px(height))
      .selected(self.page == page || (page == Page::ToolIndex && in_index))
      .on_click(Action::Navigate(page))
  }
}

impl Page {
  pub fn from_slug(slug: &str) -> Option<Self> {
    match slug {
      "image" => Some(Self::Create(Media::Image)),
      "video" => Some(Self::Create(Media::Video)),
      "audio" => Some(Self::Create(Media::Audio)),
      _ => [Self::Home, Self::Library]
        .into_iter()
        .chain(CREATE)
        .chain(STUDIO)
        .chain(Tool::ALL.into_iter().map(Self::for_tool))
        .find(|page| page.slug() == slug),
    }
  }

  pub fn for_tool(tool: Tool) -> Self {
    if tool == Tool::Canvas { Self::Draw } else { Self::Server(tool) }
  }

  pub fn slug(self) -> &'static str {
    match self {
      Self::Home => "home",
      Self::Create(Media::Image) => "create-image",
      Self::Create(Media::Video) => "create-video",
      Self::Create(Media::Audio) => "create-audio",
      Self::Server(tool) => tool.slug(),
      Self::ToolIndex => "tools",
      Self::Draw => "draw",
      Self::EditImage => "edit-image",
      Self::Stage => "stage",
      Self::EditVideo => "video-editor",
      Self::ExtractFrame => "frame-extractor",
      Self::Library => "library",
    }
  }

  pub fn label(self) -> &'static str {
    match self {
      Self::Home => "Home",
      Self::Create(media) => media.label(),
      Self::Server(tool) => tool.label(),
      Self::ToolIndex => "Tools",
      Self::Draw => "Draw",
      Self::EditImage => "Edit Image",
      Self::Stage => "3D Stage",
      Self::EditVideo => "Edit Video",
      Self::ExtractFrame => "Frame Extract",
      Self::Library => "Library",
    }
  }

  pub fn is_placeholder(self) -> bool {
    self == Self::Stage
  }

  pub fn is_canvas(self) -> bool {
    matches!(self, Self::Draw | Self::EditImage)
  }

  pub fn local_mode(self) -> Option<Mode> {
    match self {
      Self::EditVideo => Some(Mode::Editor),
      Self::ExtractFrame => Some(Mode::Frames),
      _ => None,
    }
  }

  pub fn web_url(self) -> &'static str {
    match self {
      Self::Draw | Self::EditImage => "https://app.getartcraft.com/pagedraw",
      Self::Stage => "https://app.getartcraft.com/pagescene",
      Self::EditVideo => "https://app.getartcraft.com/video-editor",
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
      Self::Server(Tool::Object) | Self::Stage => "box",
      Self::Server(Tool::World) => "globe",
      Self::Draw | Self::EditImage => "pencil",
      Self::EditVideo | Self::ExtractFrame => "film",
      Self::Server(_) | Self::ToolIndex => "wand",
      Self::Library => "library",
    }
  }

  fn section(self) -> &'static str {
    match self {
      Self::Home => "ArtCraft",
      Self::Create(_) | Self::Server(Tool::Object | Tool::World) => "Create",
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

fn header(page: Page, mock: bool) -> Node {
  let header = row()
    .key("page-header")
    .h(Length::px(t::HEADER_HEIGHT))
    .items_center()
    .px(t::XL)
    .gap(t::SM)
    .child(ui::hud(page.section(), t::MUTED))
    .child(ui::hud("›", t::MUTED))
    .child(row().key("breadcrumb-page").bg(t::INK).px(t::SM).py(t::XS).child(ui::hud(page.label(), t::BG)));
  let header = if mock {
    header.child(row().flex_1()).child(ui::hud("Mock mode", t::ACCENT_INK))
  } else {
    header
  };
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
        .child(ui::body("Create images, videos and audio. Revisit your work in the Library.", t::MUTED))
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
