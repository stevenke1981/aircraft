//! ArtCraft's square surfaces, compact controls, and three bundled type families.

use acme_theme::{Theme, ThemeColor};

pub(crate) const CHROME: ThemeColor = rgb(0x0a0a0c);
pub(crate) const BG: ThemeColor = rgb(0x121316);
pub(crate) const PANEL: ThemeColor = rgb(0x101014);
pub(crate) const CONTROLS: ThemeColor = rgb(0x1e1f22);
pub(crate) const SUNKEN: ThemeColor = rgb(0x060607);
pub(crate) const INK: ThemeColor = rgb(0xf2f1ee);
pub(crate) const WHITE: ThemeColor = rgb(0xffffff);
pub(crate) const MUTED: ThemeColor = rgb(0xa8a8a7);
pub(crate) const SIDEBAR_INK: ThemeColor = rgb(0xb8b8b8);
pub(crate) const LINE: ThemeColor = rgba(0xffffff, 0.15);
pub(crate) const CONTROL_EDGE: ThemeColor = rgb(0x6b6c70);
pub(crate) const WASH: ThemeColor = rgba(0xffffff, 0.05);
pub(crate) const SELECTED: ThemeColor = rgb(0x1e1e20);
pub(crate) const HOVER: ThemeColor = rgb(0x292a2d);
pub(crate) const ACCENT: ThemeColor = rgb(0x2d81ff);
pub(crate) const ACCENT_INK: ThemeColor = rgb(0x74aaff);
pub(crate) const INVERT_FG: ThemeColor = rgb(0x0b0b0c);
pub(crate) const BAD: ThemeColor = rgb(0xf87171);
pub(crate) const CLEAR: ThemeColor = rgba(0, 0.0);
pub(crate) const CANVAS_GOLD: ThemeColor = rgb(0xf2b740);
pub(crate) const CANVAS_GREEN: ThemeColor = rgb(0x2cb67d);
pub(crate) const CANVAS_MASK: ThemeColor = rgba(0xf95991, 0.56);
pub(crate) const CANVAS_CHECK_LIGHT: ThemeColor = rgb(0xe0e3eb);
pub(crate) const CANVAS_CHECK_DARK: ThemeColor = rgb(0xc7ceda);
pub(crate) const STAGE_BACKGROUND: ThemeColor = rgb(0x181a20);
pub(crate) const STAGE_FRAMING_GUIDE: ThemeColor = rgb(0xaec9fb);
pub(crate) const STAGE_LETTERBOX: ThemeColor = rgb(0x0b0d12);
pub(crate) const STAGE_GRID: ThemeColor = rgba(0xa4afc0, 0.10);
pub(crate) const STAGE_GRID_MAJOR: ThemeColor = rgba(0xa4afc0, 0.17);
pub(crate) const STAGE_OUTLINE: ThemeColor = rgb(0xffb65c);
pub(crate) const STAGE_AXIS_X: ThemeColor = rgb(0xff626d);
pub(crate) const STAGE_AXIS_Y: ThemeColor = rgb(0x7ee08d);
pub(crate) const STAGE_AXIS_Z: ThemeColor = rgb(0x6ba7ff);
pub(crate) const STAGE_BOX: ThemeColor = rgb(0x9aafe1);
pub(crate) const STAGE_SPHERE: ThemeColor = rgb(0x65b6a9);
pub(crate) const STAGE_CYLINDER: ThemeColor = rgb(0xdaa768);
pub(crate) const STAGE_PLANE: ThemeColor = rgb(0x303746);

pub(crate) const WINDOW_WIDTH: f32 = 1440.0;
pub(crate) const WINDOW_HEIGHT: f32 = 900.0;
pub(crate) const WINDOW_MIN_WIDTH: f32 = 960.0;
pub(crate) const WINDOW_MIN_HEIGHT: f32 = 640.0;
pub(crate) const WINDOW_SAFE_MARGIN: f32 = 48.0;
pub(crate) const SIDEBAR_WIDTH: f32 = 232.0;
pub(crate) const TITLEBAR_HEIGHT: f32 = 40.0;
pub(crate) const HEADER_HEIGHT: f32 = 48.0;
pub(crate) const NAV_HEIGHT: f32 = 32.0;
pub(crate) const NAV_COMPACT_HEIGHT: f32 = 28.0;
pub(crate) const SIDEBAR_COMPACT_AT: f32 = 690.0;
pub(crate) const CONTROL_H: f32 = 34.0;
pub(crate) const CONTROL_RADIUS: f32 = 3.0;
pub(crate) const PANEL_RADIUS: f32 = 8.0;
pub(crate) const CAPTION_W: f32 = 46.0;
pub(crate) const ICON_BUTTON: f32 = 30.0;
pub(crate) const ICON: f32 = 15.0;
pub(crate) const ICON_SMALL: f32 = 12.0;
pub(crate) const ICON_STROKE: f32 = 1.35;
pub(crate) const LINE_W: f32 = 1.0;
pub(crate) const FOCUS_W: f32 = 2.0;
pub(crate) const EDGE_GRIP: f32 = 5.0;
pub(crate) const DOUBLE_CLICK_DISTANCE: f32 = 5.0;

pub(crate) const XS: f32 = 4.0;
pub(crate) const SM: f32 = 8.0;
pub(crate) const MD: f32 = 12.0;
pub(crate) const LG: f32 = 16.0;
pub(crate) const XL: f32 = 20.0;
pub(crate) const XXL: f32 = 24.0;
pub(crate) const SPLASH_PAD: f32 = 40.0;
pub(crate) const SPLASH_WIDTH: f32 = 768.0;
pub(crate) const COMPOSER_WIDTH: f32 = 960.0;
pub(crate) const EDITOR_HEIGHT: f32 = 74.0;
pub(crate) const MENU_WIDTH: f32 = 248.0;
pub(crate) const TOAST_WIDTH: f32 = 364.0;
pub(crate) const TOAST_HEIGHT: f32 = 92.0;
pub(crate) const COMPOSER_HEIGHT: f32 = 170.0;
pub(crate) const PICKER_WIDTH: f32 = 106.0;
pub(crate) const SAMPLE_RATE_WIDTH: f32 = 132.0;
pub(crate) const COUNT_WIDTH: f32 = 64.0;
pub(crate) const MODEL_WIDTH: f32 = 172.0;
pub(crate) const GENERATE_WIDTH: f32 = 126.0;
pub(crate) const HOME_CARD_H: f32 = 124.0;
pub(crate) const HOME_CARD_W: f32 = 204.0;
pub(crate) const SPLASH_HEIGHT: f32 = 176.0;
pub(crate) const CORNER_MARK: f32 = 9.0;
pub(crate) const BODY_SIZE: f32 = 14.0;
pub(crate) const TEXT_SIZE: f32 = 16.0;
pub(crate) const HUD_SIZE: f32 = 11.0;
pub(crate) const STAGE_HINT_SIZE: f32 = 13.0;
pub(crate) const DISPLAY_SIZE: f32 = 46.0;
pub(crate) const LINE_HEIGHT: f32 = 1.34;
pub(crate) const ACCOUNT_WIDTH: f32 = 196.0;
pub(crate) const CREDIT_WIDTH: f32 = 112.0;
pub(crate) const AUTH_WIDTH: f32 = 438.0;
pub(crate) const FIELD_HEIGHT: f32 = 42.0;
pub(crate) const DIALOG_HEADING: f32 = 26.0;
pub(crate) const LIGHTBOX_WIDTH: f32 = 1080.0;
pub(crate) const LIGHTBOX_INFO_WIDTH: f32 = 254.0;
pub(crate) const LIGHTBOX_IMAGE_H: f32 = 360.0;
pub(crate) const LIGHTBOX_MIN_IMAGE_H: f32 = 220.0;
pub(crate) const LIGHTBOX_PROMPT_H: f32 = 84.0;
pub(crate) const LIGHTBOX_NAV_W: f32 = 94.0;
pub(crate) const GALLERY_CARD_W: f32 = 172.0;
pub(crate) const GALLERY_CARD_H: f32 = 150.0;
pub(crate) const GALLERY_PREVIEW_H: f32 = 101.0;
pub(crate) const GALLERY_BAR_H: f32 = 28.0;
pub(crate) const WAVEFORM_HEIGHTS: [f32; 5] = [8.0, 16.0, 25.0, 16.0, 8.0];
pub(crate) const GALLERY_MIN_HEIGHT: f32 = 222.0;
pub(crate) const GALLERY_ACTION_W: f32 = 126.0;
pub(crate) const GENERATE_LIVE_W: f32 = 168.0;
pub(crate) const MODEL_MENU_WIDTH: f32 = 338.0;
pub(crate) const PASSWORD_ADVANCE: f32 = 10.0;

pub(crate) const BODY_FACE: &str = "Inter";
pub(crate) const DISPLAY_FACE: &str = "Archivo";
pub(crate) const MONO_FACE: &str = "Geist Mono";
pub(crate) const FONTS: [&[u8]; 3] = [
  include_bytes!("../../artcraft-native/assets/fonts/Inter-Variable.ttf"),
  include_bytes!("../../artcraft-native/assets/fonts/Archivo-Variable.ttf"),
  include_bytes!("../../artcraft-native/assets/fonts/GeistMono-Variable.ttf"),
];

pub(crate) fn artcraft() -> Theme {
  let mut theme = Theme::dark();
  let colors = &mut theme.colors;
  colors.background = BG;
  colors.foreground = INK;
  colors.surface = PANEL;
  colors.surface_foreground = INK;
  colors.surface_elevated = CONTROLS;
  colors.surface_overlay = PANEL;
  colors.surface_tooltip = CONTROLS;
  colors.secondary = CONTROLS;
  colors.secondary_foreground = INK;
  colors.accent = SELECTED;
  colors.accent_foreground = ACCENT_INK;
  colors.selection_foreground = WHITE;
  colors.muted = SUNKEN;
  colors.muted_foreground = MUTED;
  colors.border = LINE;
  colors.input = CONTROL_EDGE;
  colors.ring = ACCENT_INK;
  colors.primary = WHITE;
  colors.primary_foreground = INVERT_FG;
  colors.primary_hover = rgb(0xe5e7eb);
  colors.primary_pressed = rgb(0xcbd5e1);
  colors.ghost_hover = HOVER;
  colors.ghost_pressed = SELECTED;
  colors.disabled_bg = CONTROLS;
  colors.disabled_foreground = MUTED;
  colors.danger = rgb(0xd33242);
  colors.danger_hover = rgb(0xb82432);
  colors.danger_pressed = rgb(0x961d2a);
  theme.radii.sm = CONTROL_RADIUS;
  theme.radii.md = CONTROL_RADIUS;
  theme.radii.lg = CONTROL_RADIUS;
  theme.typography.body = BODY_SIZE;
  theme.typography.label = BODY_SIZE;
  theme.typography.line_height = LINE_HEIGHT;
  theme.control_heights.md = CONTROL_H;
  theme
}

const fn rgb(hex: u32) -> ThemeColor {
  rgba(hex, 1.0)
}

const fn rgba(hex: u32, alpha: f32) -> ThemeColor {
  let [_, red, green, blue] = hex.to_be_bytes();
  ThemeColor::rgba(red as f32 / 255.0, green as f32 / 255.0, blue as f32 / 255.0, alpha)
}
