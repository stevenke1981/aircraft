//! Stage viewport, scene controls, Outliner, and numeric inspector.

use acme_core::{ImageFit, Rect, Rgba8Image};
use acme_layout::Length;
use acme_style::{FontWeight, Styled, TextAlign};
use acme_ui::painter_bridge::theme_color;
use acme_ui::{Button, ContainerBuilder, LabelWrap, LivePoliteness, canvas, column, label_builder, row, text_input};
use artcraft_stage::viewport::{Axis, Space, ViewportRect};
use artcraft_stage::{PrimitiveKind, StageCamera, StageTool};
use glam::Vec2;

use super::capture::{CaptureStatus, UPLOAD_UNAVAILABLE};
use super::{CAMERA_PREVIEW_LABEL, CameraField, Field, FieldGroup, NumberField, StageAction};
use crate::shell::{Action, Page};
use crate::theme as t;
use crate::ui::{self, Node};

pub(super) const OBJECTS_PER_PAGE: usize = 4;

const AXES: [(Axis, &str); 3] = [(Axis::X, "X"), (Axis::Y, "Y"), (Axis::Z, "Z")];

pub(super) struct Panel<'a> {
  pub image: Option<Rgba8Image>,
  pub render_state: Option<&'a str>,
  pub render_error: bool,
  pub nodes: Vec<ObjectRow<'a>>,
  pub page: usize,
  pub tool: StageTool,
  pub space: Space,
  pub snap: bool,
  pub can_undo: bool,
  pub can_redo: bool,
  pub can_edit: bool,
  pub fields: [String; 9],
  pub notice: Option<&'a str>,
  pub maybe_project_name: Option<&'a str>,
  pub project_busy: bool,
  pub asset_capacity: usize,
  pub camera: CameraPanel<'a>,
}

pub(super) struct CameraPanel<'a> {
  pub maybe_camera: Option<&'a StageCamera>,
  pub inspector: bool,
  pub preview: bool,
  pub can_capture: bool,
  pub can_retry: bool,
  pub output: CaptureStatus,
}

pub(super) struct ObjectRow<'a> {
  pub id: &'a str,
  pub name: &'a str,
  pub kind: &'a str,
  pub visible: bool,
  pub locked: bool,
  pub supported: bool,
  pub maybe_model: Option<ModelStatus<'a>>,
  pub selected: bool,
}

#[derive(Clone, Copy)]
pub(super) enum ModelStatus<'a> {
  Loading,
  Ready,
  Failed(&'a str),
}

pub(super) fn view(panel: Panel<'_>, width: f32, height: f32) -> Node {
  let width = width - 2.0 * t::MD;
  let heading_size = if width < t::SPLASH_WIDTH { t::DIALOG_HEADING } else { t::DISPLAY_SIZE };
  let heading_height = line_height(heading_size).max(t::CONTROL_H);
  let toolbar_height = t::NAV_COMPACT_HEIGHT + 2.0 * (t::XS + t::LINE_W);
  let work_height =
    (height - heading_height - toolbar_height - 2.0 * t::NAV_HEIGHT - 6.0 * t::SM).max(t::GALLERY_MIN_HEIGHT);
  let side_width = t::LIGHTBOX_INFO_WIDTH;
  let viewport_width = width - side_width - t::MD;
  let selected = panel.nodes.iter().find(|node| node.selected);
  let status_height = selected
    .filter(|node| matches!(node.maybe_model, Some(ModelStatus::Failed(_))))
    .map_or(0.0, |_| model_error_height() + t::XS);
  let count = panel.nodes.len();
  let compact_outliner = count > 1 && work_height < sidebar_height(1, count) + status_height;
  let columns = if compact_outliner { 2 } else { 1 };
  let compact_inspector = work_height < sidebar_height(columns, count) + status_height;
  let sidebar = if panel.camera.inspector {
    camera_inspector(&panel.camera, side_width)
  } else {
    column()
      .key("stage-sidebar")
      .w(Length::px(side_width))
      .gap(t::XS)
      .child(outliner(&panel, selected, side_width, compact_outliner))
      .child(inspector(&panel, selected, side_width, compact_inspector))
      .build()
  };

  column()
    .key("stage-workspace")
    .flex_1()
    .items_center()
    .py(t::SM)
    .gap(t::SM)
    .child(header(width, heading_size, heading_height))
    .child(project_controls(&panel, width))
    .child(render_controls(&panel.camera, width))
    .child(toolbar(&panel, width, toolbar_height, selected))
    .child(
      row()
        .key("stage-workbench")
        .w(Length::px(width))
        .items_start()
        .gap(t::MD)
        .child(viewport(&panel, viewport_width, work_height))
        .child(sidebar),
    )
    .build()
}

fn render_controls(panel: &CameraPanel<'_>, width: f32) -> Node {
  let camera_label = if panel.maybe_camera.is_some() { "Render camera" } else { "Add render camera" };
  let camera_width = if panel.maybe_camera.is_some() { 132.0 } else { 146.0 };
  let mut controls = row()
    .key("stage-render-controls")
    .size(width, t::NAV_HEIGHT)
    .items_center()
    .gap(t::XS)
    .child(
      toggle("stage-camera-settings", camera_label, camera_width, panel.inspector)
        .on_click(Action::Stage(StageAction::CameraSettings)),
    )
    .child(
      toggle("stage-camera-view", "View through camera", 172.0, panel.preview)
        .disabled(panel.maybe_camera.is_none())
        .on_click(Action::Stage(StageAction::ToggleCameraView)),
    )
    .child(action("stage-save-png", "Save PNG", 88.0, StageAction::CapturePng, panel.can_capture));
  if panel.output.busy {
    controls = controls.child(action(
      "stage-capture-cancel",
      if panel.output.cancelling { "Cancelling…" } else { "Cancel capture" },
      116.0,
      StageAction::CancelCapture,
      true,
    ));
  } else if panel.can_retry && panel.can_capture {
    controls = controls.child(action("stage-capture-retry", "Retry capture", 116.0, StageAction::RetryCapture, true));
  }
  controls = if panel.output.upload_available {
    controls.child(action(
      "stage-capture-upload",
      "Upload to Library",
      134.0,
      StageAction::UploadCapture,
      panel.output.can_upload,
    ))
  } else {
    controls.child(label_builder(UPLOAD_UNAVAILABLE).font_size(t::STAGE_HINT_SIZE).color(t::MUTED).build())
  };
  controls.build()
}

fn project_controls(panel: &Panel<'_>, width: f32) -> Node {
  let mut controls = row()
    .key("stage-project-controls")
    .size(width, t::NAV_HEIGHT)
    .items_center()
    .gap(t::SM)
    .child(action(
      "stage-project-open",
      "Open project",
      112.0,
      StageAction::OpenProject,
      !panel.project_busy,
    ))
    .child(action(
      "stage-project-save",
      "Save project",
      112.0,
      StageAction::SaveProject,
      !panel.project_busy,
    ))
    .child(action(
      "stage-import-glb",
      "Import GLB",
      108.0,
      StageAction::ImportGlb,
      true,
    ))
    .child(
      label_builder("Library models unavailable")
        .w(Length::px(180.0))
        .font_size(t::STAGE_HINT_SIZE)
        .color(t::MUTED)
        .build(),
    );
  if let Some(name) = panel.maybe_project_name {
    controls = controls.child(
      label_builder(name)
        .w(Length::px((width - 554.0).max(0.0)))
        .font_size(t::STAGE_HINT_SIZE)
        .truncate(true)
        .color(t::MUTED)
        .build(),
    );
  }
  controls.build()
}

fn header(width: f32, font_size: f32, height: f32) -> Node {
  let mut shapes = row().key("stage-add-primitives").items_center().gap(t::XS).child(ui::hud("Add", t::MUTED));
  for (shape, label, width) in [
    (PrimitiveKind::Box, "Box", t::COUNT_WIDTH),
    (PrimitiveKind::Sphere, "Sphere", t::COUNT_WIDTH + t::XS),
    (PrimitiveKind::Plane, "Plane", t::COUNT_WIDTH),
    (PrimitiveKind::Cylinder, "Cylinder", t::COUNT_WIDTH + t::MD),
  ] {
    shapes = shapes.child(action(format!("stage-add/{label}"), label, width, StageAction::Add(shape), true));
  }

  row()
    .key("stage-heading")
    .w(Length::px(width))
    .h(Length::px(height))
    .items_center()
    .gap(t::SM)
    .child(
      row().key("stage-title").child(
        label_builder("3D Stage")
          .font_size(font_size)
          .font_weight(FontWeight::SemiBold)
          .color(t::INK)
          .build(),
      ),
    )
    .child(row().flex_1())
    .child(shapes)
    .child(
      ui::control("stage-web", "Open in web app")
        .w(Length::px(t::GENERATE_LIVE_W))
        .trailing_icon("external")
        .on_click(Action::OpenWebTool(Page::Stage)),
    )
    .build()
}

fn toolbar(panel: &Panel<'_>, width: f32, height: f32, selected: Option<&ObjectRow<'_>>) -> Node {
  let mut modes = row().key("stage-modes").gap(t::XS);
  for (tool, label) in [
    (StageTool::Select, "Select"),
    (StageTool::Translate, "Move"),
    (StageTool::Rotate, "Rotate"),
    (StageTool::Scale, "Scale"),
  ] {
    modes = modes.child(
      toggle(
        format!("stage-tool/{label}"),
        label,
        if tool == StageTool::Rotate {
          t::COUNT_WIDTH + t::MD
        } else {
          t::COUNT_WIDTH
        },
        panel.tool == tool,
      )
      .on_click(Action::Stage(StageAction::Tool(tool))),
    );
  }
  let local = panel.space == Space::Local;
  let space = if local { "Local" } else { "World" };
  let snap = if panel.snap { "Snap on" } else { "Snap off" };
  let can_frame = !panel.camera.preview && selected.is_some_and(|node| node.visible && node.supported);
  row()
    .key("stage-toolbar")
    .size(width, height)
    .items_center()
    .gap(t::SM)
    .padding(t::XS)
    .bg(t::PANEL)
    .border(t::LINE_W, t::LINE)
    .rounded(t::CONTROL_RADIUS)
    .child(modes)
    .child(
      row()
        .key("stage-space-and-snap")
        .gap(t::XS)
        .child(toggle("stage-space", space, t::COUNT_WIDTH, local).on_click(Action::Stage(StageAction::ToggleSpace)))
        .child(
          toggle("stage-snap", snap, t::COUNT_WIDTH + t::MD, panel.snap)
            .on_click(Action::Stage(StageAction::ToggleSnap)),
        )
        .child(action("stage-frame", "Frame", t::COUNT_WIDTH, StageAction::Frame, can_frame)),
    )
    .child(row().flex_1())
    .child(
      row()
        .key("stage-history")
        .gap(t::XS)
        .child(action("stage-undo", "Undo", t::COUNT_WIDTH, StageAction::Undo, panel.can_undo))
        .child(action("stage-redo", "Redo", t::COUNT_WIDTH, StageAction::Redo, panel.can_redo)),
    )
    .build()
}

fn viewport(panel: &Panel<'_>, width: f32, height: f32) -> Node {
  let inner = width - 2.0 * t::LINE_W;
  let surface_height = height - viewport_footer_height() - 2.0 * t::LINE_W;
  let image = panel.image.clone();
  let aspect = panel.camera.maybe_camera.filter(|_| panel.camera.preview).map(|camera| camera.output().aspect());
  let label = if aspect.is_some() { CAMERA_PREVIEW_LABEL } else { "3D viewport" };
  let surface = canvas()
    .key("stage-viewport")
    .size(inner, surface_height)
    .accessible_label(label)
    .on_click(Action::Stage(StageAction::Viewport))
    .paint(move |painter, rect, _| {
      let maybe_frame = aspect.map(|aspect| {
        let viewport = ViewportRect {
          origin: Vec2::new(rect.origin.x.get(), rect.origin.y.get()),
          size: Vec2::new(rect.size.width.get(), rect.size.height.get()),
          scale: 1.0,
        };
        let frame = viewport.fit_aspect(aspect);
        painter.fill_rect(rect, theme_color(t::STAGE_LETTERBOX));
        frame
      });
      let image_rect = maybe_frame.map_or(rect, |frame| Rect::new(frame.origin.x, frame.origin.y, frame.size.x, frame.size.y));
      if let Some(image) = &image {
        painter.image_fit(image_rect, image.clone(), ImageFit::Fill);
      } else {
        painter.fill_rect(image_rect, theme_color(t::STAGE_BACKGROUND));
      }
      if let Some(frame) = maybe_frame {
        let Vec2 { x, y } = frame.origin;
        let Vec2 { x: width, y: height } = frame.size;
        let line = t::LINE_W.min(width).min(height);
        let ink = theme_color(t::STAGE_FRAMING_GUIDE);
        for edge in [
          Rect::new(x, y, width, line),
          Rect::new(x, y + height - line, width, line),
          Rect::new(x, y, line, height),
          Rect::new(x + width - line, y, line, height),
        ] {
          painter.fill_rect(edge, ink);
        }
      }
    })
    .build();

  column()
    .key("stage-view-frame")
    .size(width, height)
    .bg(t::PANEL)
    .border(t::LINE_W, t::LINE)
    .rounded(t::CONTROL_RADIUS)
    .child(surface)
    .child(viewport_footer(panel, inner))
    .build()
}

fn viewport_footer(panel: &Panel<'_>, width: f32) -> Node {
  let mut bar = row().key("stage-status").size(width, t::NAV_HEIGHT).items_center().gap(t::XS).px(t::SM);
  let text = if panel.render_error {
    panel.render_state.unwrap_or("The viewport could not start.")
  } else {
    let fallback = if panel.camera.preview {
      "Toggle View through camera to orbit."
    } else if panel.image.is_some() {
      "Right-drag orbit · Middle-drag pan · Wheel zoom"
    } else {
      "Preparing the 3D viewport…"
    };
    let capacity =
      (panel.asset_capacity != 0).then_some("Some models could not be drawn. Select a placeholder for details.");
    let output = (!panel.camera.output.message.is_empty()).then_some(panel.camera.output.message.as_str());
    if panel.camera.output.busy {
      output.or(panel.notice)
    } else {
      panel.notice.or(output)
    }
    .or(capacity)
    .or(panel.render_state)
    .unwrap_or(fallback)
  };
  let retry_width = if panel.render_error { t::GALLERY_ACTION_W + t::XS } else { 0.0 };
  let failed = panel.render_error || (panel.notice.is_none() && panel.camera.output.failed);
  let ink = if failed { t::BAD } else { t::MUTED };
  let live = if failed { LivePoliteness::Assertive } else { LivePoliteness::Polite };
  bar = bar.child(
    label_builder(text)
      .w(Length::px(width - 2.0 * t::SM - retry_width))
      .max_h(Length::px(t::NAV_HEIGHT))
      .font_size(t::STAGE_HINT_SIZE)
      .wrap(LabelWrap::Word)
      .color(ink)
      .live(live)
      .build(),
  );
  if panel.render_error {
    bar = bar.child(action("stage-retry", "Retry viewport", t::GALLERY_ACTION_W, StageAction::RetryViewport, true));
  }
  let (hint, ink) = if panel.camera.preview {
    ("Q Select · W Move · E Rotate · R Scale", t::MUTED)
  } else if panel.tool == StageTool::Scale && panel.space == Space::World {
    ("World scale uses local axis weights.", t::ACCENT_INK)
  } else {
    ("Q Select · W Move · E Rotate · R Scale · F Frame", t::MUTED)
  };
  column()
    .key("stage-viewport-footer")
    .size(width, viewport_footer_height())
    .pb(t::XS)
    .child(bar)
    .child(
      row().key("stage-viewport-shortcuts").px(t::SM).child(
        label_builder(hint)
          .w(Length::px(width - 2.0 * t::SM))
          .font_size(t::STAGE_HINT_SIZE)
          .truncate(true)
          .color(ink)
          .live(LivePoliteness::Polite)
          .build(),
      ),
    )
    .build()
}

fn outliner(panel: &Panel<'_>, selected: Option<&ObjectRow<'_>>, width: f32, compact: bool) -> Node {
  let inner = card_inner(width);
  let count = panel.nodes.len();
  let page_count = count.div_ceil(OBJECTS_PER_PAGE).max(1);
  let page = panel.page.min(page_count - 1);
  let first = page * OBJECTS_PER_PAGE;
  let last = (first + OBJECTS_PER_PAGE).min(count);
  let columns = if compact { 2 } else { 1 };
  let item_width = (inner - (columns - 1) as f32 * t::XS) / columns as f32;
  let page_button_width = t::COUNT_WIDTH + t::LG;
  let mut listing = column()
    .key("stage-object-list")
    .size(inner, outliner_list_height(columns, count))
    .gap(t::XS);
  for (slot, objects) in panel.nodes[first..last].chunks(columns).enumerate() {
    let mut line = row().key(format!("stage-object-line/{slot}")).gap(t::XS);
    for object in objects {
      line = line.child(object_selector(object, item_width, compact));
    }
    listing = listing.child(line);
  }
  if count == 0 {
    listing = listing.child(ui::body("Add a primitive to start.", t::MUTED));
  }

  let mut outliner = card("stage-outliner", width)
    .child(
      row()
        .key("stage-outliner-heading")
        .items_center()
        .gap(t::XS)
        .child(ui::hud("Outliner", t::INK))
        .child(row().flex_1())
        .child(
          label_builder(format!("{count} {}", if count == 1 { "object" } else { "objects" }))
            .font_size(t::HUD_SIZE)
            .color(t::MUTED)
            .live(LivePoliteness::Polite)
            .build(),
        ),
    )
    .child(listing);
  if page_count > 1 {
    outliner = outliner.child(
      row()
        .key("stage-outliner-pagination")
        .items_center()
        .gap(t::XS)
        .child(action("stage-page-back", "Previous", page_button_width, StageAction::OutlinerPage(-1), page > 0))
        .child(
          label_builder(format!("{} / {page_count}", page + 1))
            .w(Length::px(inner - 2.0 * (page_button_width + t::XS)))
            .text_align(TextAlign::Center)
            .font_size(t::HUD_SIZE)
            .color(t::MUTED)
            .live(LivePoliteness::Polite)
            .build(),
        )
        .child(action(
          "stage-page-next",
          "Next",
          page_button_width,
          StageAction::OutlinerPage(1),
          page + 1 < page_count,
        )),
    );
  }
  if let Some(object) = selected
    && let Some(ModelStatus::Failed(error)) = object.maybe_model
  {
    let retry_width = t::COUNT_WIDTH;
    outliner = outliner.child(
      row()
        .key("stage-asset-error")
        .size(inner, model_error_height())
        .items_center()
        .gap(t::XS)
        .child(
          label_builder(error)
            .w(Length::px(inner - retry_width - t::XS))
            .max_h(Length::px(model_error_height()))
            .font_size(t::STAGE_HINT_SIZE)
            .wrap(LabelWrap::Word)
            .color(t::BAD)
            .live(LivePoliteness::Polite)
            .build(),
        )
        .child(action(
          "stage-asset-retry",
          "Retry",
          retry_width,
          StageAction::RetryAsset(object.id.to_owned()),
          true,
        )),
    );
  }
  outliner.build()
}

fn object_selector(object: &ObjectRow<'_>, width: f32, compact: bool) -> Node {
  let title = object_title(object);
  let mut button =
    toggle(format!("stage-object/{}", object.id), &title, width, object.selected).text_align(TextAlign::Left);
  if !compact {
    button = button.leading_icon("box");
  }
  if object.selected && !compact {
    button = button.trailing_icon("check");
  }
  button.on_click(Action::Stage(StageAction::Select(object.id.to_owned())))
}

fn inspector(panel: &Panel<'_>, selected: Option<&ObjectRow<'_>>, width: f32, compact: bool) -> Node {
  let inner = card_inner(width);
  let label_width = if compact { t::COUNT_WIDTH + t::MD } else { 0.0 };
  let field_width = (inner - 2.0 * t::XS - if compact { label_width + t::XS } else { 0.0 }) / 3.0;
  let heading = selected.map_or_else(|| "No selection".to_owned(), object_title);
  let mut axes = row().key("stage-inspector-axes").gap(t::XS);
  if compact {
    axes = axes.child(row().w(Length::px(label_width)));
  }
  for ((_, axis), ink) in AXES.into_iter().zip([t::STAGE_AXIS_X, t::STAGE_AXIS_Y, t::STAGE_AXIS_Z]) {
    axes = axes.child(
      label_builder(axis)
        .w(Length::px(field_width))
        .font_size(t::HUD_SIZE)
        .font_weight(FontWeight::SemiBold)
        .text_align(TextAlign::Center)
        .color(ink)
        .build(),
    );
  }
  let mut inspector = card("stage-inspector", width)
    .child(
      row()
        .key("stage-inspector-heading")
        .items_center()
        .gap(t::XS)
        .child(ui::hud("Inspector", t::INK))
        .child(row().flex_1())
        .child(
          label_builder(heading)
            .w(Length::px(inner - t::LIGHTBOX_NAV_W))
            .text_align(TextAlign::Right)
            .font_size(t::HUD_SIZE)
            .truncate(true)
            .color(t::MUTED)
            .live(LivePoliteness::Polite)
            .build(),
        ),
    )
    .child(axes);
  for (index, (group, label, slug)) in [
    (FieldGroup::Position, "Position", "position"),
    (FieldGroup::Rotation, "Rotation", "rotation"),
    (FieldGroup::Scale, "Scale", "scale"),
  ]
  .into_iter()
  .enumerate()
  {
    let caption = if group == FieldGroup::Rotation { "Rotation (°)" } else { label };
    let heading = label_builder(caption).font_size(t::HUD_SIZE).color(t::MUTED);
    let mut fields = row().key(format!("stage-fields/{slug}")).gap(t::XS).items_center();
    if compact {
      fields = fields.child(heading.clone().w(Length::px(label_width)).build());
    }
    for (axis_index, (axis, axis_label)) in AXES.into_iter().enumerate() {
      let units = if group == FieldGroup::Rotation { " (degrees)" } else { "" };
      let label = format!("{label} {axis_label}{units}");
      let field = text_input(format!("stage-field/{slug}/{}", axis_label.to_ascii_lowercase()))
        .label(label)
        .value(&panel.fields[index * AXES.len() + axis_index])
        .w(Length::px(field_width))
        .h(Length::px(t::CONTROL_H))
        .disabled(!panel.can_edit);
      fields = fields.child(field.on_change(Action::Stage(StageAction::Edit(NumberField::Object(Field { group, axis })))));
    }
    inspector = if compact {
      inspector.child(fields)
    } else {
      inspector.child(column().key(format!("stage-inspector/{slug}")).gap(t::XS).child(heading.build()).child(fields))
    };
  }

  let button_width = (inner - 2.0 * t::XS) / 3.0;
  let enabled = selected.is_some();
  let locked = selected.is_some_and(|node| node.locked);
  let visible = selected.is_some_and(|node| node.visible);
  inspector
    .child(
      row()
        .key("stage-object-actions")
        .gap(t::XS)
        .child(
          toggle("stage-visible", "Visible", button_width, visible)
            .disabled(!enabled)
            .on_click(Action::Stage(StageAction::ToggleVisibility)),
        )
        .child(
          toggle("stage-locked", "Lock", button_width, locked)
            .disabled(!enabled)
            .on_click(Action::Stage(StageAction::ToggleLock)),
        )
        .child(action("stage-delete", "Delete", button_width, StageAction::Delete, enabled && !locked)),
    )
    .build()
}

fn camera_inspector(panel: &CameraPanel<'_>, width: f32) -> Node {
  let inner = card_inner(width);
  let mut inspector = card("stage-camera-inspector", width).child(ui::hud("Render camera", t::INK));
  let Some(camera) = panel.maybe_camera else {
    return inspector
      .child(label_builder("Add a render camera to frame a PNG.").font_size(t::STAGE_HINT_SIZE).color(t::MUTED).build())
      .build();
  };
  let field_width = (inner - 2.0 * t::XS) / 3.0;
  for (rotation, caption, unit) in [(false, "Position (m)", "metres"), (true, "Rotation (°)", "degrees")] {
    let slug = if rotation { "rotation" } else { "position" };
    let mut fields = row().key(format!("stage-camera-{slug}")).gap(t::XS);
    for ((axis, axis_label), ink) in AXES.into_iter().zip([t::STAGE_AXIS_X, t::STAGE_AXIS_Y, t::STAGE_AXIS_Z]) {
      let field = if rotation { CameraField::Rotation(axis) } else { CameraField::Position(axis) };
      fields = fields.child(
        column()
          .key(format!("stage-camera-{slug}/{axis_label}"))
          .gap(t::XS)
          .child(ui::hud(axis_label, ink))
          .child(camera_input(
            camera,
            field,
            format!("stage-camera-value/{slug}/{axis_label}"),
            format!("Camera {} {axis_label} ({unit})", if rotation { "rotation" } else { "position" }),
            field_width,
          )),
      );
    }
    inspector = inspector.child(ui::hud(caption, t::MUTED)).child(fields);
  }
  let resolution_width = (inner - t::XS) * 0.5;
  inspector
    .child(
      row()
        .key("stage-camera-lens")
        .items_center()
        .gap(t::XS)
        .child(label_builder("Focal length (mm)").w(Length::px(inner - field_width - t::XS)).font_size(t::STAGE_HINT_SIZE).color(t::INK).build())
        .child(camera_input(camera, CameraField::FocalLength, "stage-focal-length", "Focal length (mm)".into(), field_width)),
    )
    .child(
      row()
        .key("stage-camera-output-size")
        .gap(t::XS)
        .child(
          column()
            .key("stage-camera-output-width")
            .gap(t::XS)
            .child(ui::hud("Width (px)", t::MUTED))
            .child(camera_input(camera, CameraField::Width, "stage-output-width", "Output width (pixels)".into(), resolution_width)),
        )
        .child(
          column()
            .key("stage-camera-output-height")
            .gap(t::XS)
            .child(ui::hud("Height (px)", t::MUTED))
            .child(camera_input(camera, CameraField::Height, "stage-output-height", "Output height (pixels)".into(), resolution_width)),
        ),
    )
    .child(
      label_builder(format!("Output aspect {:.3}:1", camera.output().aspect()))
        .font_size(t::STAGE_HINT_SIZE)
        .color(t::MUTED)
        .live(LivePoliteness::Polite)
        .build(),
    )
    .build()
}

fn camera_input(camera: &StageCamera, field: CameraField, key: impl Into<String>, label: String, width: f32) -> Node {
  text_input(key.into())
    .label(label)
    .value(field.display(camera))
    .w(Length::px(width))
    .h(Length::px(t::CONTROL_H))
    .on_change(Action::Stage(StageAction::Edit(NumberField::Camera(field))))
}

fn object_title(object: &ObjectRow<'_>) -> String {
  let name = if object.name.trim().is_empty() { object.kind } else { object.name };
  let state = object_state(object);
  state.map_or_else(|| name.to_owned(), |state| format!("{name} · {state}"))
}

fn object_state(object: &ObjectRow<'_>) -> Option<&'static str> {
  match object.maybe_model {
    Some(ModelStatus::Loading) => return Some("Loading"),
    Some(ModelStatus::Failed(_)) => return Some("Placeholder"),
    _ => {},
  }
  match (object.supported, object.visible, object.locked) {
    (false, _, _) => Some("Unavailable"),
    (true, false, true) => Some("Hidden, locked"),
    (true, false, false) => Some("Hidden"),
    (true, true, true) => Some("Locked"),
    (true, true, false) => None,
  }
}

fn card(key: &str, width: f32) -> ContainerBuilder<Action> {
  column()
    .key(key)
    .w(Length::px(width))
    .padding(t::SM)
    .gap(t::XS)
    .bg(t::PANEL)
    .border(t::LINE_W, t::LINE)
    .rounded(t::CONTROL_RADIUS)
}

fn action(key: impl Into<String>, label: &str, width: f32, action: StageAction, enabled: bool) -> Node {
  ui::control(key, label)
    .size(acme_ui::ButtonSize::Small)
    .w(Length::px(width))
    .h(Length::px(t::NAV_COMPACT_HEIGHT))
    .disabled(!enabled)
    .on_click(Action::Stage(action))
}

fn toggle(key: impl Into<String>, label: &str, width: f32, selected: bool) -> Button<Action> {
  let (ink, border, weight) = if selected {
    (t::ACCENT_INK, t::ACCENT_INK, FontWeight::SemiBold)
  } else {
    (t::INK, t::CONTROL_EDGE, FontWeight::Normal)
  };
  ui::control(key, label)
    .size(acme_ui::ButtonSize::Small)
    .w(Length::px(width))
    .h(Length::px(t::NAV_COMPACT_HEIGHT))
    .text_color(ink)
    .font_weight(weight)
    .border(t::LINE_W, border)
    .with_accessibility_toggled(selected)
    .selected(selected)
}

fn line_height(size: f32) -> f32 {
  (size * t::LINE_HEIGHT).ceil()
}

fn viewport_footer_height() -> f32 {
  t::NAV_HEIGHT + line_height(t::STAGE_HINT_SIZE) + t::XS
}

fn model_error_height() -> f32 {
  3.0 * line_height(t::STAGE_HINT_SIZE)
}

fn card_inner(width: f32) -> f32 {
  width - 2.0 * (t::SM + t::LINE_W)
}

fn outliner_list_height(columns: usize, count: usize) -> f32 {
  let rows = count.clamp(1, OBJECTS_PER_PAGE).div_ceil(columns) as f32;
  rows * t::NAV_COMPACT_HEIGHT + (rows - 1.0) * t::XS
}

fn sidebar_height(outliner_columns: usize, count: usize) -> f32 {
  let padding = 2.0 * t::SM;
  // Include the extra vertical space in AcmeUI's measured HUD captions.
  let caption = line_height(t::HUD_SIZE) + 2.0 * t::LINE_W;
  let pagination = if count > OBJECTS_PER_PAGE {
    t::NAV_COMPACT_HEIGHT + t::XS
  } else {
    0.0
  };
  let outliner = padding + caption + outliner_list_height(outliner_columns, count) + pagination + t::XS;
  let inspector = padding + 5.0 * caption + 3.0 * t::CONTROL_H + t::NAV_COMPACT_HEIGHT + 8.0 * t::XS;
  outliner + inspector + t::XS
}
