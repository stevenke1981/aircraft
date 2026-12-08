//! Converts one AcmeUI tree and layout into a Scene, hit regions, and AccessKit nodes.

use accesskit::{Action as AccessAction, Role, Toggled, TreeUpdate};
use acme_accessibility::{build_tree_update_with_binding, to_access_id};
use acme_core::{CursorHint, HitRegionSpec, HitTestLayer, Logical, NodeId, Painter, Rect};
use acme_layout::{LayoutNode, LayoutSnapshot};
use acme_style::{Style, TextAlign};
use acme_theme::Theme;
use acme_ui::painter_bridge::{node_logical_rect, theme_color};
use acme_ui::retained_binding::RetainedBinding;
use acme_ui::{Button, ButtonState, WidgetNode};
use anyhow::Result;

use crate::editor::PromptEditor;
use crate::editor::secret::SecretEditor;
use crate::local_media::LocalAction;
use crate::paint::PaintAction;
use crate::shell::{Action, Page};
use crate::stage::{CAMERA_PREVIEW_LABEL, NumberField, StageAction};
use crate::theme as t;
use crate::ui::Node;
use crate::ui::icons::Icons;
use crate::ui::text::{TextStyle, TextSystem};
use crate::view_model::Picker;

#[derive(Default)]
pub(crate) struct Controls {
  pub buttons: Vec<Control>,
  pub hit: HitTestLayer,
  pub maybe_drag: Option<Rect<Logical>>,
  maybe_options: Option<NodeId>,
  maybe_heading: Option<NodeId>,
  maybe_dialog: Option<NodeId>,
  maybe_stage_outliner: Option<NodeId>,
  maybe_stage_objects: Option<NodeId>,
  maybe_stage_inspector: Option<NodeId>,
  maybe_camera_inspector: Option<NodeId>,
}

pub(crate) struct Control {
  pub id: NodeId,
  pub action: Action,
  pub rect: Rect<Logical>,
}

pub(crate) struct Draw<'a> {
  pub theme: &'a Theme,
  pub snapshot: &'a LayoutSnapshot,
  pub text: &'a mut TextSystem,
  pub editor: &'a mut PromptEditor,
  pub username: &'a mut PromptEditor,
  pub password: &'a mut SecretEditor,
  pub maybe_stage_editor: Option<(NumberField, &'a mut PromptEditor)>,
  pub icons: &'a Icons,
  pub scale: f32,
  pub maybe_hover: Option<NodeId>,
  pub maybe_pressed: Option<NodeId>,
  pub maybe_focus: Option<NodeId>,
}

pub(crate) struct AccessView {
  pub page: Page,
  pub maybe_picker: Option<Picker>,
  pub maybe_dialog: Option<&'static str>,
}

impl Controls {
  pub fn collect(node: &Node, layout: &LayoutNode, snapshot: &LayoutSnapshot) -> Self {
    let mut controls = Self::default();
    controls.add(node, layout, snapshot);
    controls
  }

  pub fn action(&self, id: NodeId) -> Option<&Action> {
    self.buttons.iter().find(|item| item.id == id).map(|item| &item.action)
  }

  pub fn id(&self, action: &Action) -> Option<NodeId> {
    self.buttons.iter().find(|item| &item.action == action).map(|item| item.id)
  }

  fn add(&mut self, node: &Node, layout: &LayoutNode, snapshot: &LayoutSnapshot) {
    if let Some(rect) = node_logical_rect(snapshot, layout.id) {
      let maybe_button = match node {
        WidgetNode::Button(button) => button.activate().map(|action| (action, CursorHint::Pointer)),
        WidgetNode::Canvas(canvas) => canvas.activate().map(|action| (action, CursorHint::Pointer)),
        WidgetNode::TextInput(input) if !input.disabled => {
          input.message.as_ref().map(|action| (action, CursorHint::Text))
        },
        WidgetNode::Row(row) if row.key.as_ref().is_some_and(|key| key.as_str() == "window-drag") => {
          self.maybe_drag = Some(rect);
          None
        },
        WidgetNode::Column(column) if column.key.as_ref().is_some_and(|key| key.as_str() == "picker-options") => {
          self.maybe_options = Some(layout.id);
          None
        },
        WidgetNode::Column(column) if column.key.as_ref().is_some_and(|key| key.as_str() == "dialog") => {
          self.maybe_dialog = Some(layout.id);
          None
        },
        WidgetNode::Column(column) if column.key.as_ref().is_some_and(|key| key.as_str() == "stage-outliner") => {
          self.maybe_stage_outliner = Some(layout.id);
          None
        },
        WidgetNode::Column(column)
          if column
            .key
            .as_ref()
            .is_some_and(|key| key.as_str() == "stage-object-list") =>
        {
          self.maybe_stage_objects = Some(layout.id);
          None
        },
        WidgetNode::Column(column) if column.key.as_ref().is_some_and(|key| key.as_str() == "stage-inspector") => {
          self.maybe_stage_inspector = Some(layout.id);
          None
        },
        WidgetNode::Column(column) if column.key.as_ref().is_some_and(|key| key.as_str() == "stage-camera-inspector") => {
          self.maybe_camera_inspector = Some(layout.id);
          None
        },
        WidgetNode::Row(row) if row.key.as_ref().is_some_and(|key| key.as_str() == "stage-title") => {
          self.maybe_heading = layout.children.first().map(|child| child.id);
          None
        },
        WidgetNode::Label(label) if label.font_size == Some(t::DISPLAY_SIZE) => {
          self.maybe_heading = Some(layout.id);
          None
        },
        _ => None,
      };
      if let Some((action, cursor)) = maybe_button {
        self.hit.push_region(HitRegionSpec::rect(layout.id, rect).cursor(cursor));
        self.buttons.push(Control { id: layout.id, action: action.clone(), rect });
      }
    }
    for (child, child_layout) in node.children().iter().zip(&layout.children) {
      self.add(child, child_layout, snapshot);
    }
  }
}

impl Draw<'_> {
  pub fn paint(&mut self, painter: &mut Painter<'_>, node: &Node, layout: &LayoutNode) -> Result<()> {
    if let Some(rect) = node_logical_rect(self.snapshot, layout.id) {
      let key = layout.id.get() * 4;
      match node {
        WidgetNode::Row(container) | WidgetNode::Column(container) => {
          self.surface(painter, rect, &container.style);
          if container.key.as_ref().is_some_and(|key| key.as_str() == "splash") {
            corner_marks(painter, rect);
          }
        },
        WidgetNode::Label(label) => {
          let style = TextStyle::label(label);
          self.text.paint(painter, key, rect, &label.text, style, self.scale)?;
        },
        WidgetNode::Button(button) => self.button(painter, rect, layout.id, button)?,
        WidgetNode::Canvas(canvas) => {
          canvas.paint_into(painter, rect, self.theme);
          let focused = self.maybe_focus == Some(layout.id);
          let hovered = self.maybe_hover == Some(layout.id);
          if canvas.activate().is_some() && (focused || hovered) {
            painter.rounded_rect_bordered(
              rect,
              t::CONTROL_RADIUS,
              theme_color(t::CLEAR),
              t::FOCUS_W,
              theme_color(if focused { t::ACCENT_INK } else { t::WHITE }),
            );
          }
        },
        WidgetNode::TextInput(input) => {
          let focused = self.maybe_focus == Some(layout.id);
          painter.rounded_rect_bordered(
            rect,
            t::CONTROL_RADIUS,
            theme_color(t::SUNKEN),
            if focused { t::FOCUS_W } else { t::LINE_W },
            theme_color(if focused { t::ACCENT_INK } else { t::CONTROL_EDGE }),
          );
          let field = inset(rect, t::MD, t::SM);
          if let Some(Action::Stage(StageAction::Edit(which))) = &input.message {
            let field = inset(
              rect,
              t::XS,
              (rect.size.height.get() - t::BODY_SIZE * t::LINE_HEIGHT) * 0.5,
            );
            if focused
              && let Some((active, editor)) = &mut self.maybe_stage_editor
              && which == active
            {
              editor.paint(painter, self.text, field, true, self.scale)?;
            } else {
              let ink = if input.disabled { t::MUTED } else { t::INK };
              let style = TextStyle {
                truncate: true,
                ..TextStyle::body(ink)
              };
              self.text.paint(painter, key, field, &input.value, style, self.scale)?;
            }
          } else if input.disabled
            && let Some(placeholder) = &input.placeholder
          {
            self.text.paint(painter, key, field, placeholder, TextStyle::body(t::MUTED), self.scale)?;
          } else if input.message == Some(Action::EditPassword) {
            self.password.paint(painter, field, focused);
          } else {
            let editor = if input.message == Some(Action::EditUsername) {
              &mut self.username
            } else {
              &mut self.editor
            };
            editor.paint(painter, self.text, field, focused, self.scale)?;
            if input.value.is_empty()
              && editor.preedit.is_empty()
              && let Some(placeholder) = &input.placeholder
            {
              let text_rect = Rect::new(
                field.origin.x.get() + t::XS,
                field.origin.y.get(),
                field.size.width.get() - t::XS,
                t::BODY_SIZE * t::LINE_HEIGHT,
              );
              self.text.paint(painter, key, text_rect, placeholder, TextStyle::body(t::MUTED), self.scale)?;
            }
          }
        },
        _ => {},
      }
    }
    for (child, child_layout) in node.children().iter().zip(&layout.children) {
      self.paint(painter, child, child_layout)?;
    }
    Ok(())
  }

  fn button(
    &mut self,
    painter: &mut Painter<'_>,
    rect: Rect<Logical>,
    id: NodeId,
    button: &Button<Action>,
  ) -> Result<()> {
    let state = ButtonState {
      hovered: self.maybe_hover == Some(id),
      pressed: self.maybe_pressed == Some(id),
      focused: self.maybe_focus == Some(id),
    };
    let resolved = button.resolve_style(self.theme, state);
    let key = button.key.as_str();
    let icon_only = key.starts_with("icon/");
    let fill = if icon_only && button.disabled {
      t::CLEAR
    } else if key == "icon/close" && state.hovered {
      self.theme.colors.danger_hover
    } else {
      resolved.background
    };
    let border = if state.focused { resolved.focus } else { resolved.border };
    let border_width = if state.focused { t::FOCUS_W } else { button.resolved_border_width() };
    let radius = button.style.border_radius.unwrap_or(t::CONTROL_RADIUS);
    painter.rounded_rect_bordered(rect, radius, theme_color(fill), border_width, theme_color(border));
    let (x, y, w, h) = rect_parts(rect);
    if key.starts_with("nav/") && button.is_selected() {
      painter.fill_rect(Rect::new(x - t::SM, y + t::SM, t::FOCUS_W, h - t::SM * 2.0), theme_color(t::WHITE));
    }
    let ink = if key == "icon/close" && state.hovered { t::WHITE } else { resolved.foreground };
    let icon_y = y + (h - t::ICON) * 0.5;
    if let Some(icon) = &button.leading_icon {
      let icon_x = if icon_only { x + (w - t::ICON) * 0.5 } else { x + t::MD };
      self.icons.paint(painter, icon, Rect::new(icon_x, icon_y, t::ICON, t::ICON), theme_color(ink));
    }
    if icon_only {
      return Ok(());
    }
    let maybe_trailing = button.trailing_icon.as_deref();
    if let Some(icon) = maybe_trailing {
      self.icons.paint(
        painter,
        icon,
        Rect::new(x + w - t::MD - t::ICON_SMALL, y + (h - t::ICON_SMALL) * 0.5, t::ICON_SMALL, t::ICON_SMALL),
        theme_color(ink),
      );
    }
    let left = if button.leading_icon.is_some() {
      t::MD + t::ICON + t::SM
    } else {
      t::SM
    };
    let right = if maybe_trailing.is_some() {
      t::MD + t::ICON_SMALL + t::XS
    } else {
      t::SM
    };
    let label_rect = Rect::new(x + left, y, (w - left - right).max(0.0), h);
    let style = TextStyle {
      size: if key.starts_with("picker/") && key != "picker/model" {
        t::HUD_SIZE
      } else {
        t::BODY_SIZE
      },
      align: if button.leading_icon.is_some() {
        TextAlign::Left
      } else {
        button.style.text_align.unwrap_or(TextAlign::Center)
      },
      weight: button.style.font_weight.unwrap_or_default(),
      truncate: true,
      ..TextStyle::body(ink)
    };
    self
      .text
      .paint(painter, id.get() * 4, label_rect, &button.label, style, self.scale)?;
    Ok(())
  }

  fn surface(&self, painter: &mut Painter<'_>, rect: Rect<Logical>, style: &Style) {
    if style.background.is_some() || style.border_width.is_some() {
      let resolve = |maybe_color: Option<acme_style::ColorToken>| {
        theme_color(maybe_color.map_or(t::CLEAR, |color| color.resolve(self.theme)))
      };
      painter.rounded_rect_bordered(
        rect,
        style.border_radius.unwrap_or_default(),
        resolve(style.background),
        style.border_width.unwrap_or_default(),
        resolve(style.border_color),
      );
    }
  }
}

pub(crate) fn accessibility(
  node: &Node,
  snapshot: &LayoutSnapshot,
  binding: &RetainedBinding<'_>,
  controls: &Controls,
  maybe_focus: Option<NodeId>,
  view: AccessView,
) -> TreeUpdate {
  let mut update = build_tree_update_with_binding(node, snapshot, binding, maybe_focus, None);
  let maybe_root = update.tree.as_ref().map(|tree| tree.root);
  for (id, access) in &mut update.nodes {
    if Some(*id) == maybe_root {
      access.set_role(Role::Window);
      access.set_label("ArtCraft");
    }
    if Some(*id) == controls.maybe_options.map(to_access_id)
      && let (Page::Create(media), Some(picker)) = (view.page, view.maybe_picker)
    {
      access.set_role(Role::ListBox);
      access.set_label(picker.label(media));
    }
    if Some(*id) == controls.maybe_dialog.map(to_access_id)
      && let Some(name) = view.maybe_dialog
    {
      access.set_role(Role::Dialog);
      access.set_label(name);
      access.set_modal();
    }
    if Some(*id) == controls.maybe_heading.map(to_access_id) {
      access.set_role(Role::Heading);
      access.set_level(1);
    }
    if Some(*id) == controls.maybe_stage_outliner.map(to_access_id) {
      access.set_role(Role::Group);
      access.set_label("Outliner");
    }
    if Some(*id) == controls.maybe_stage_objects.map(to_access_id) {
      access.set_role(Role::ListBox);
      access.set_label("Scene objects");
    }
    if Some(*id) == controls.maybe_stage_inspector.map(to_access_id) {
      access.set_role(Role::Group);
      access.set_label("Inspector");
    }
    if Some(*id) == controls.maybe_camera_inspector.map(to_access_id) {
      access.set_role(Role::Group);
      access.set_label("Render camera settings");
    }
    if matches!(access.role(), Role::Label | Role::Heading)
      && access.label().is_none()
      && let Some(value) = access.value().map(str::to_owned)
    {
      access.set_label(value);
    }
    if access.role() == Role::Label
      && access.value().is_none()
      && let Some(label) = access.label().map(str::to_owned)
    {
      access.set_value(label);
    }
    let maybe_action = controls.buttons.iter().find(|item| to_access_id(item.id) == *id).map(|item| &item.action);
    match maybe_action {
      Some(Action::EditPrompt) => {
        access.set_role(Role::MultilineTextInput);
        access.add_action(AccessAction::SetValue);
      },
      Some(Action::EditUsername) => access.add_action(AccessAction::SetValue),
      Some(Action::Stage(StageAction::Edit(_))) => {
        access.set_role(Role::TextInput);
        access.add_action(AccessAction::SetValue);
      },
      Some(Action::Stage(StageAction::Viewport)) => {
        access.set_role(Role::Canvas);
        if access.label().is_none() {
          access.set_label("3D viewport");
        }
        access.remove_action(AccessAction::Click);
        access.set_description(format!(
          "{} Q selects, W moves, E rotates and R scales. X, Y or Z chooses an axis. Brackets nudge the selection.",
          if access.label() == Some(CAMERA_PREVIEW_LABEL) {
            "Toggle View through camera to return to orbit navigation."
          } else {
            "Arrow keys orbit. Shift and arrow keys pan. Plus and minus zoom. F frames the selected object."
          },
        ));
      },
      Some(Action::Stage(StageAction::Select(_))) => {
        access.set_role(Role::ListBoxOption);
        access.set_selected(access.toggled() == Some(Toggled::True));
        access.clear_toggled();
      },
      Some(Action::EditPassword) => {
        access.set_role(Role::PasswordInput);
        access.clear_value();
        access.remove_action(AccessAction::SetValue);
      },
      Some(Action::OpenMedia(_, _)) => {
        access.set_role(Role::Button);
        access.add_action(AccessAction::Click);
        access.add_action(AccessAction::Focus);
      },
      Some(Action::Local(LocalAction::Scrub { millis, duration })) => {
        access.set_role(Role::Slider);
        access.set_numeric_value(*millis as f64 / 1000.0);
        access.set_min_numeric_value(0.0);
        access.set_max_numeric_value(*duration as f64 / 1000.0);
        access.set_numeric_value_step(0.1);
        access.remove_action(AccessAction::Click);
        access.add_action(AccessAction::SetValue);
        access.add_action(AccessAction::Increment);
        access.add_action(AccessAction::Decrement);
        access.add_action(AccessAction::Focus);
      },
      Some(Action::Resource(_) | Action::OpenWebTool(_)) => access.set_role(Role::Link),
      Some(Action::Paint(PaintAction::Surface)) => {
        access.set_description("Use the arrow keys to move. Press Space or Enter to apply the current tool.");
      },
      Some(Action::TogglePicker(picker)) => {
        let expanded = view.maybe_picker == Some(*picker);
        access.set_role(Role::ComboBox);
        access.set_expanded(expanded);
        access.add_action(if expanded { AccessAction::Collapse } else { AccessAction::Expand });
        if expanded && let Some(options) = controls.maybe_options {
          access.set_controls(vec![to_access_id(options)]);
        }
        if let Page::Create(media) = view.page {
          let label = access.label().unwrap_or(picker.label(media));
          access.set_label(format!("{label}, {}", picker.label(media)));
        }
      },
      Some(Action::Choose(_, _)) => access.set_role(Role::ListBoxOption),
      Some(Action::Navigate(target)) if access.role() == Role::Tab => {
        access.set_role(Role::Button);
        access.clear_selected();
        access.set_toggled(if view.page == *target {
          Toggled::True
        } else {
          Toggled::False
        });
      },
      _ => {},
    }
  }
  update
}

fn corner_marks(painter: &mut Painter<'_>, rect: Rect<Logical>) {
  let (x, y, w, h) = rect_parts(rect);
  let ink = theme_color(t::CONTROL_EDGE);
  for (left, top, dx, dy) in
    [(x, y, 1.0, 1.0), (x + w, y, -1.0, 1.0), (x, y + h, 1.0, -1.0), (x + w, y + h, -1.0, -1.0)]
  {
    let p = acme_core::Point::new(left, top);
    painter.line(p, acme_core::Point::new(left + dx * t::CORNER_MARK, top), t::LINE_W, ink);
    painter.line(p, acme_core::Point::new(left, top + dy * t::CORNER_MARK), t::LINE_W, ink);
  }
}

fn inset(rect: Rect<Logical>, horizontal: f32, vertical: f32) -> Rect<Logical> {
  let (x, y, w, h) = rect_parts(rect);
  Rect::new(x + horizontal, y + vertical, (w - horizontal * 2.0).max(1.0), (h - vertical * 2.0).max(1.0))
}

fn rect_parts(rect: Rect<Logical>) -> (f32, f32, f32, f32) {
  (rect.origin.x.get(), rect.origin.y.get(), rect.size.width.get(), rect.size.height.get())
}
