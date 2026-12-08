//! AcmeUI supplies the scene renderer. This host owns the winit window and
//! wires its AccessKit adapter before making the window visible.

use std::path::PathBuf;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use accesskit::Affine;
use accesskit_winit::{Adapter, Event as AccessEvent, WindowEvent as AccessWindowEvent};
use acme_core::{CursorHint, Logical, Point, Scene};
use acme_render_wgpu::{Renderer, SurfaceAction};
use anyhow::{Context, Result, bail};
use artcraft_core::repaint::Repaint;
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalPosition, LogicalSize, PhysicalPosition};
use winit::event::{ElementState, Ime, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::ModifiersState;
use winit::window::{CursorIcon, ResizeDirection, Window, WindowId};

use crate::app::{App, Effect};
use crate::diagnostics::{self, Diagnostics, WindowSpec};
use crate::local_media::{Dialog as LocalDialog, Mode as LocalMode};
use crate::paint::Dialog as PaintDialog;
use crate::server_tools::Tool;
use crate::stage::{StageButton, StageDialog};
use crate::theme as t;
use crate::workspace::Workspace;

const DOUBLE_CLICK: Duration = Duration::from_millis(500);

#[cfg(windows)]
fn screen_pointer(_window: &Window) -> Option<(f64, f64)> {
  // winit's OLE drop event carries the file path without the drop coordinates.
  inputkit::mouse::try_position().map(|(x, y)| (f64::from(x), f64::from(y)))
}

#[cfg(target_os = "macos")]
fn screen_pointer(window: &Window) -> Option<(f64, f64)> {
  use core_graphics::event::CGEvent;
  use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};

  let source = CGEventSource::new(CGEventSourceStateID::CombinedSessionState).ok()?;
  let point = CGEvent::new(source).ok()?.location();
  let scale = window.scale_factor();
  Some((point.x * scale, point.y * scale))
}

#[cfg(any(
  target_os = "linux",
  target_os = "freebsd",
  target_os = "openbsd",
  target_os = "netbsd",
  target_os = "dragonfly"
))]
fn screen_pointer(_window: &Window) -> Option<(f64, f64)> {
  use x11rb::connection::Connection;
  use x11rb::protocol::xproto::ConnectionExt;

  let (connection, screen) = x11rb::connect(None).ok()?;
  let root = connection.setup().roots.get(screen)?.root;
  let point = connection.query_pointer(root).ok()?.reply().ok()?;
  point
    .same_screen
    .then_some((f64::from(point.root_x), f64::from(point.root_y)))
}

#[cfg(not(any(
  windows,
  target_os = "macos",
  target_os = "linux",
  target_os = "freebsd",
  target_os = "openbsd",
  target_os = "netbsd",
  target_os = "dragonfly"
)))]
fn screen_pointer(_window: &Window) -> Option<(f64, f64)> {
  None
}

struct Host {
  app: App,
  proxy: EventLoopProxy<HostEvent>,
  maybe_window: Option<LiveWindow>,
  maybe_window_spec: Option<WindowSpec>,
  screenshot: Screenshot,
  maybe_access_dump: Option<PathBuf>,
  screenshot_exit: bool,
  maybe_failure: Option<anyhow::Error>,
  maybe_repaint_at: Option<Instant>,
  maybe_update_at: Option<Instant>,
}

enum HostEvent {
  Accessibility(AccessEvent),
  Repaint,
  RepaintAt(Instant),
  ScreenshotFinished(Result<()>),
}

struct Screenshot {
  maybe_path: Option<PathBuf>,
  pending: bool,
}

struct ProxyRepaint(EventLoopProxy<HostEvent>);

struct LiveWindow {
  access: Adapter,
  proxy: EventLoopProxy<HostEvent>,
  window: Arc<Window>,
  renderer: Renderer,
  pointer: Point<Logical>,
  modifiers: ModifiersState,
  maybe_drag_press: Option<(Instant, Point<Logical>)>,
  ime_allowed: bool,
  maybe_scale: Option<f64>,
  maybe_previous_present: Option<Instant>,
}

pub(crate) fn run(diagnostics: Diagnostics) -> Result<()> {
  let event_loop = EventLoop::<HostEvent>::with_user_event().build().context("create ArtCraft event loop")?;
  let proxy = event_loop.create_proxy();
  let workspace = if diagnostics.mock {
    Workspace::mock()
  } else {
    Workspace::online(Arc::new(ProxyRepaint(proxy.clone())))
  };
  let mut app = App::new(workspace, diagnostics.page)?;
  if let Some(path) = diagnostics.maybe_stage_project {
    app.open_stage_project(path);
  }
  if diagnostics.stage_camera_preview {
    app.stage_preview_for_diagnostics();
  }
  let mut host = Host {
    app,
    proxy,
    maybe_window: None,
    maybe_window_spec: diagnostics.maybe_window_spec,
    screenshot: Screenshot { maybe_path: diagnostics.maybe_screenshot, pending: false },
    maybe_access_dump: diagnostics.maybe_access_dump,
    screenshot_exit: diagnostics.screenshot_exit,
    maybe_failure: None,
    maybe_repaint_at: None,
    maybe_update_at: None,
  };
  event_loop.run_app(&mut host).context("run ArtCraft event loop")?;
  host.maybe_failure.map_or(Ok(()), Err)
}

impl From<AccessEvent> for HostEvent {
  fn from(event: AccessEvent) -> Self {
    Self::Accessibility(event)
  }
}

impl Repaint for ProxyRepaint {
  fn request_repaint(&self) {
    let _ = self.0.send_event(HostEvent::Repaint);
  }

  fn request_repaint_after(&self, delay: Duration) {
    if let Some(at) = Instant::now().checked_add(delay) {
      let _ = self.0.send_event(HostEvent::RepaintAt(at));
    }
  }
}

impl ApplicationHandler<HostEvent> for Host {
  fn resumed(&mut self, event_loop: &ActiveEventLoop) {
    if self.maybe_window.is_none() {
      match LiveWindow::new(event_loop, self.proxy.clone(), self.maybe_window_spec) {
        Ok(window) => self.maybe_window = Some(window),
        Err(error) => {
          self.maybe_failure = Some(error);
          event_loop.exit();
        },
      }
    }
  }

  fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
    let Some(live) = self.maybe_window.as_mut().filter(|live| live.window.id() == id) else {
      return;
    };
    live.access.process_event(&live.window, &event);
    let redraw = matches!(event, WindowEvent::RedrawRequested);
    match live.event(
      &mut self.app,
      event,
      &mut self.screenshot,
      &mut self.maybe_access_dump,
    ) {
      Ok(()) if redraw => {
        self.maybe_update_at = self.app.deadline(Instant::now());
        if self.screenshot_complete() {
          event_loop.exit();
        }
      },
      Ok(()) => {},
      Err(error) => {
        self.maybe_failure = Some(error);
        event_loop.exit();
      },
    }
  }

  fn user_event(&mut self, event_loop: &ActiveEventLoop, event: HostEvent) {
    let event = match event {
      HostEvent::Accessibility(event) => event,
      HostEvent::Repaint => {
        self.wake();
        return;
      },
      HostEvent::RepaintAt(at) => {
        self.maybe_repaint_at = Some(self.maybe_repaint_at.map_or(at, |queued| queued.min(at)));
        return;
      },
      HostEvent::ScreenshotFinished(result) => {
        self.screenshot.pending = false;
        if let Err(error) = result {
          self.maybe_failure = Some(error);
          event_loop.exit();
        } else if self.screenshot_complete() {
          event_loop.exit();
        }
        return;
      },
    };
    let Some(live) = self.maybe_window.as_mut().filter(|live| live.window.id() == event.window_id) else {
      return;
    };
    match event.window_event {
      AccessWindowEvent::ActionRequested(request) => {
        if let Some(effect) = self.app.access_action(request) {
          live.effect(&mut self.app, effect);
        }
        live.window.request_redraw();
      },
      AccessWindowEvent::InitialTreeRequested => live.window.request_redraw(),
      AccessWindowEvent::AccessibilityDeactivated => {},
    }
  }

  fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
    let now = Instant::now();
    let needs_update = self.maybe_update_at.is_some_and(|at| at <= now);
    let needs_repaint = self.maybe_repaint_at.is_some_and(|at| at <= now);
    if needs_update {
      self.maybe_update_at = None;
    }
    if needs_repaint {
      self.maybe_repaint_at = None;
    }
    if needs_update || needs_repaint {
      self.wake();
    }
    if self.app.can_close() && !self.screenshot.pending {
      event_loop.exit();
      return;
    }
    let next = self.maybe_update_at.into_iter().chain(self.maybe_repaint_at).min();
    event_loop.set_control_flow(next.map_or(ControlFlow::Wait, ControlFlow::WaitUntil));
  }
}

impl Host {
  fn screenshot_complete(&self) -> bool {
    self.screenshot_exit && self.screenshot.maybe_path.is_none() && !self.screenshot.pending && self.maybe_access_dump.is_none()
  }

  fn wake(&mut self) {
    if let Some(live) = &self.maybe_window
      && live.window.is_minimized() != Some(true)
    {
      live.window.request_redraw();
      return;
    }
    let now = Instant::now();
    self.app.advance(now);
    self.maybe_update_at = self.app.deadline(now);
  }
}

impl LiveWindow {
  fn new(
    event_loop: &ActiveEventLoop,
    proxy: EventLoopProxy<HostEvent>,
    maybe_spec: Option<WindowSpec>,
  ) -> Result<Self> {
    let mut attributes = Window::default_attributes()
      .with_title("ArtCraft")
      .with_inner_size(LogicalSize::new(t::WINDOW_WIDTH, t::WINDOW_HEIGHT))
      .with_min_inner_size(LogicalSize::new(t::WINDOW_MIN_WIDTH, t::WINDOW_MIN_HEIGHT))
      .with_decorations(false)
      .with_visible(false);
    if let Some(spec) = maybe_spec {
      let actual = LogicalSize::new(spec.size.0, spec.size.1).to_physical::<u32>(spec.scale);
      attributes = attributes.with_inner_size(actual).with_min_inner_size(
        LogicalSize::new(t::WINDOW_MIN_WIDTH, t::WINDOW_MIN_HEIGHT).to_physical::<u32>(spec.scale),
      );
      if let Some(monitor) = event_loop.primary_monitor() {
        let physical = monitor.size();
        let origin = monitor.position();
        attributes = attributes.with_position(PhysicalPosition::new(
          origin.x + (physical.width.saturating_sub(actual.width) / 2) as i32,
          origin.y + (physical.height.saturating_sub(actual.height) / 3) as i32,
        ));
      }
    } else if let Some(monitor) = event_loop.primary_monitor() {
      let scale = monitor.scale_factor();
      let physical = monitor.size();
      let logical = physical.to_logical::<f32>(scale);
      let width = (logical.width - t::WINDOW_SAFE_MARGIN).clamp(t::WINDOW_MIN_WIDTH, t::WINDOW_WIDTH);
      let height = (logical.height - t::WINDOW_SAFE_MARGIN).clamp(t::WINDOW_MIN_HEIGHT, t::WINDOW_HEIGHT);
      let size = LogicalSize::new(width, height);
      let actual = size.to_physical::<u32>(scale);
      let origin = monitor.position();
      attributes = attributes.with_inner_size(size).with_position(PhysicalPosition::new(
        origin.x + (physical.width.saturating_sub(actual.width) / 2) as i32,
        origin.y + (physical.height.saturating_sub(actual.height) / 3) as i32,
      ));
    }
    let window = Arc::new(event_loop.create_window(attributes).context("open ArtCraft window")?);
    let access = Adapter::with_event_loop_proxy(event_loop, &window, proxy.clone());
    let size = window.inner_size();
    let maybe_scale = maybe_spec.map(|spec| spec.scale);
    let scale = maybe_scale.unwrap_or_else(|| window.scale_factor());
    let renderer = pollster::block_on(Renderer::new(window.clone(), size.width, size.height, scale as f32))
      .context("initialize AcmeUI wgpu renderer")?;
    window.set_visible(true);
    window.request_redraw();
    if maybe_scale.is_some() {
      log::info!(
        "Stage diagnostic window {}x{} render_scale={scale:.2} os_scale={:.2}",
        size.width,
        size.height,
        window.scale_factor()
      );
    }
    Ok(Self {
      access,
      proxy,
      window,
      renderer,
      pointer: Point::new(0.0, 0.0),
      modifiers: ModifiersState::empty(),
      maybe_drag_press: None,
      ime_allowed: false,
      maybe_scale,
      maybe_previous_present: None,
    })
  }

  fn event(
    &mut self,
    app: &mut App,
    event: WindowEvent,
    screenshot: &mut Screenshot,
    access_dump: &mut Option<PathBuf>,
  ) -> Result<()> {
    let maybe_effect = match event {
      WindowEvent::RedrawRequested => return self.redraw(app, screenshot, access_dump),
      WindowEvent::CloseRequested => Some(Effect::Close),
      WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
        self.resize();
        None
      },
      WindowEvent::Focused(false) => {
        app.window_blur();
        None
      },
      WindowEvent::ModifiersChanged(modifiers) => {
        self.modifiers = modifiers.state();
        return Ok(());
      },
      WindowEvent::CursorMoved { position, .. } => {
        let point = position.to_logical::<f32>(self.scale());
        self.pointer = Point::new(point.x, point.y);
        let cursor = if let Some(edge) = self.resize_edge() {
          resize_cursor(edge)
        } else if app.over_paint_canvas(self.pointer) {
          CursorIcon::Crosshair
        } else {
          cursor_icon(app.cursor(self.pointer))
        };
        self.window.set_cursor(cursor);
        if !app.pointer_move(self.pointer) {
          return Ok(());
        }
        None
      },
      WindowEvent::CursorLeft { .. } => {
        app.pointer_leave();
        None
      },
      WindowEvent::DroppedFile(path) if app.can_drop_stage_file() => {
        if let Some(at) = self.drop_point() {
          app.drop_stage_file(path, at);
        } else {
          app.notify_error("Could not locate the file drop. Use Import GLB to choose the model.".into());
        }
        None
      },
      WindowEvent::MouseInput { state, button: MouseButton::Left, .. } => {
        self.pointer_button(app, state.is_pressed())
      },
      WindowEvent::MouseInput { state: ElementState::Pressed, button: MouseButton::Right, .. }
        if app.in_title_drag(self.pointer) =>
      {
        self.window.show_window_menu(LogicalPosition::new(self.pointer.x.get(), self.pointer.y.get()));
        None
      },
      WindowEvent::MouseInput {
        state,
        button: button @ (MouseButton::Right | MouseButton::Middle),
        ..
      } => {
        let button = if button == MouseButton::Right {
          StageButton::Orbit
        } else {
          StageButton::Pan
        };
        if !app.stage_button(button, state.is_pressed(), self.pointer) {
          return Ok(());
        }
        None
      },
      WindowEvent::MouseWheel { delta, .. } => {
        let steps = match delta {
          MouseScrollDelta::LineDelta(_, y) => y,
          MouseScrollDelta::PixelDelta(pixels) => (pixels.y / f64::from(t::BODY_SIZE)) as f32,
        };
        if !app.stage_wheel(self.pointer, steps) && !app.wheel(self.pointer, -steps.round() as i32) {
          return Ok(());
        }
        None
      },
      WindowEvent::KeyboardInput { event, is_synthetic: false, .. } if event.state.is_pressed() => {
        app.key(event.logical_key.as_ref(), event.text.as_deref(), self.modifiers, event.repeat)
      },
      WindowEvent::Ime(Ime::Preedit(text, _)) => {
        app.ime_preedit(text);
        None
      },
      WindowEvent::Ime(Ime::Commit(text)) => {
        app.ime_commit(&text);
        None
      },
      WindowEvent::Ime(Ime::Disabled) => {
        app.ime_preedit(String::new());
        None
      },
      _ => return Ok(()),
    };
    if let Some(effect) = maybe_effect {
      self.effect(app, effect);
    }
    self.window.request_redraw();
    Ok(())
  }

  fn redraw(
    &mut self,
    app: &mut App,
    screenshot: &mut Screenshot,
    access_dump: &mut Option<PathBuf>,
  ) -> Result<()> {
    let size = self.window.inner_size();
    if size.width == 0 || size.height == 0 {
      app.advance(Instant::now());
      return Ok(());
    }
    let started = Instant::now();
    let scale = self.scale();
    let logical = size.to_logical::<f32>(scale);
    app.set_maximized(self.window.is_maximized());
    let mut frame = app.frame(logical.width, logical.height, scale as f32)?;
    app.request_stage_frame();
    if let Some(root) = frame.access.tree.as_ref().map(|tree| tree.root)
      && let Some((_, node)) = frame.access.nodes.iter_mut().find(|(id, _)| *id == root)
    {
      node.set_transform(Affine::scale(scale));
    }
    self.sync_ime(app);
    let scene_ms = started.elapsed().as_secs_f64() * 1000.0;
    let rendered = self.renderer.render_scene(&frame.scene);
    log::debug!(
      "ArtCraft frame {rendered:?}: {:.2} ms (scene {scene_ms:.2} ms), {} commands",
      started.elapsed().as_secs_f64() * 1000.0,
      frame.scene.commands().len()
    );
    match rendered {
      SurfaceAction::Rendered => {
        let now = Instant::now();
        if let Some(last) = self.maybe_previous_present.replace(now) {
          log::debug!(
            "ArtCraft presentation spacing_ms={:.3}",
            now.duration_since(last).as_secs_f64() * 1000.0
          );
        }
        app.frame_presented();
        if (screenshot.maybe_path.is_some() || access_dump.is_some()) && app.screenshot_ready()? {
          if let Some(path) = screenshot.maybe_path.take() {
            self.start_screenshot(path, size.width, size.height, scale as f32, frame.scene)?;
            screenshot.pending = true;
          }
          if let Some(path) = access_dump.take() {
            diagnostics::write_access(&path, &frame.access, scale as f32)?;
          }
        }
      },
      SurfaceAction::Reconfigure => {
        self.resize();
        self.window.request_redraw();
      },
      SurfaceAction::DeviceLost => {
        self.renderer.on_device_lost().context("recover AcmeUI GPU device")?;
        self.window.request_redraw();
      },
      SurfaceAction::Skip => {},
      SurfaceAction::Exit => bail!("AcmeUI renderer stopped presenting the ArtCraft window"),
    }
    self.access.update_if_active(|| frame.access);
    Ok(())
  }

  fn start_screenshot(&self, path: PathBuf, width: u32, height: u32, scale: f32, scene: Scene) -> Result<()> {
    let proxy = self.proxy.clone();
    thread::Builder::new()
      .name("artcraft-diagnostic-png".into())
      .spawn(move || {
        let result = diagnostics::write_png(&path, width, height, scale, &scene);
        let _ = proxy.send_event(HostEvent::ScreenshotFinished(result));
      })
      .context("start the diagnostic PNG worker")?;
    Ok(())
  }

  fn sync_ime(&mut self, app: &App) {
    let editing = app.editing();
    if editing != self.ime_allowed {
      self.window.set_ime_allowed(editing);
      self.ime_allowed = editing;
    }
    if editing {
      let point = app.caret();
      let scale = self.scale();
      self.window.set_ime_cursor_area(
        LogicalPosition::new(point.x.get(), point.y.get()).to_physical::<i32>(scale),
        LogicalSize::new(t::LINE_W, t::BODY_SIZE * t::LINE_HEIGHT).to_physical::<u32>(scale),
      );
    }
  }

  fn effect(&self, app: &mut App, effect: Effect) {
    match effect {
      Effect::Close => app.request_close(),
      Effect::Minimize => self.window.set_minimized(true),
      Effect::Maximize => self.window.set_maximized(!self.window.is_maximized()),
      Effect::OpenUrl(url) => {
        if let Err(error) = open::that_detached(url) {
          app.notify_error(format!("Could not open the browser: {error}"));
        }
      },
      Effect::SaveMedia { gallery, token, filename } => {
        if let Some(path) =
          rfd::FileDialog::new().set_parent(self.window.as_ref()).set_file_name(filename).save_file()
        {
          app.save_media(gallery, &token, path);
        }
      },
      Effect::PickToolInput { tool, reference, limit } => {
        let dialog = rfd::FileDialog::new().set_parent(self.window.as_ref());
        let dialog = if tool == Tool::BackgroundChange && !reference {
          dialog.add_filter("Video files", &["mp4"])
        } else {
          dialog.add_filter("Image files", &["png", "jpg", "jpeg", "webp"])
        };
        let files = if limit > 1 {
          dialog.pick_files().unwrap_or_default()
        } else {
          dialog.pick_file().into_iter().collect()
        };
        app.choose_tool_files(tool, reference, files);
      },
      Effect::SaveToolOutput { tool, key, filename } => {
        if let Some(path) =
          rfd::FileDialog::new().set_parent(self.window.as_ref()).set_file_name(filename).save_file()
        {
          app.save_tool_output(tool, &key, path);
        }
      },
      Effect::LocalDialog(action) => {
        let dialog = rfd::FileDialog::new().set_parent(self.window.as_ref());
        match action {
          LocalDialog::Pick(mode) => {
            let dialog = dialog.add_filter("Videos", &["mp4", "mov", "mkv", "webm", "avi", "m4v"]);
            let files = if mode == LocalMode::Editor {
              dialog.pick_files().unwrap_or_default()
            } else {
              dialog.pick_file().into_iter().collect()
            };
            app.open_local_media(mode, files);
          },
          LocalDialog::Save(mode) => {
            let dialog = if mode == LocalMode::Frames {
              dialog.add_filter("PNG image", &["png"]).set_file_name("frame.png")
            } else {
              dialog.add_filter("MP4 video", &["mp4"]).set_file_name("timeline.mp4")
            };
            if let Some(path) = dialog.save_file() {
              app.save_local_media(mode, path);
            }
          },
        }
      },
      Effect::PaintDialog(action) => {
        let dialog = rfd::FileDialog::new().set_parent(self.window.as_ref());
        match action {
          PaintDialog::Open => {
            if let Some(path) = dialog.add_filter("Images", &["png", "jpg", "jpeg", "webp", "gif"]).pick_file() {
              app.open_paint_image(path);
            }
          },
          PaintDialog::Save => {
            if let Some(path) = dialog.add_filter("PNG image", &["png"]).set_file_name("canvas.png").save_file() {
              app.save_paint_image(path);
            }
          },
        }
      },
      Effect::StageDialog(action) => {
        let dialog = rfd::FileDialog::new().set_parent(self.window.as_ref());
        let path = match action {
          StageDialog::Import => dialog.add_filter("Binary glTF model", &["glb"]).pick_file(),
          StageDialog::OpenProject => dialog.add_filter("Stage project", &["json"]).pick_file(),
          StageDialog::SaveProject => dialog
            .add_filter("Stage project", &["json"])
            .set_file_name(app.stage_project_name().unwrap_or("Untitled.stage.json"))
            .save_file(),
          StageDialog::CapturePng => dialog.add_filter("PNG image", &["png"]).set_file_name("Stage.png").save_file(),
        };
        if let Some(path) = path {
          app.stage_dialog_result(action, path);
        } else {
          app.stage_dialog_cancelled(action);
        }
      },
    }
  }

  fn pointer_button(&mut self, app: &mut App, pressed: bool) -> Option<Effect> {
    if pressed && let Some(edge) = self.resize_edge() {
      if let Err(error) = self.window.drag_resize_window(edge) {
        log::debug!("Could not start native window resize: {error}");
      }
      return None;
    }
    if pressed && app.in_title_drag(self.pointer) {
      let now = Instant::now();
      if self.maybe_drag_press.take().is_some_and(|(then, point)| {
        now.duration_since(then) <= DOUBLE_CLICK
          && (self.pointer.x.get() - point.x.get()).hypot(self.pointer.y.get() - point.y.get())
            <= t::DOUBLE_CLICK_DISTANCE
      }) {
        return Some(Effect::Maximize);
      }
      self.maybe_drag_press = Some((now, self.pointer));
      if let Err(error) = self.window.drag_window() {
        log::debug!("Could not start native window drag: {error}");
      }
      return None;
    }
    app.pointer_button(pressed, self.pointer)
  }

  fn resize(&mut self) {
    let size = self.window.inner_size();
    self.renderer.resize(size.width, size.height, self.scale() as f32);
  }

  fn scale(&self) -> f64 {
    self.maybe_scale.unwrap_or_else(|| self.window.scale_factor())
  }

  fn drop_point(&self) -> Option<Point<Logical>> {
    let origin = self.window.inner_position().ok()?;
    let (x, y) = screen_pointer(&self.window)?;
    let point =
      PhysicalPosition::new(x - f64::from(origin.x), y - f64::from(origin.y)).to_logical::<f32>(self.scale());
    Some(Point::new(point.x, point.y))
  }

  fn resize_edge(&self) -> Option<ResizeDirection> {
    if self.window.is_maximized() {
      return None;
    }
    let size = self.window.inner_size().to_logical::<f32>(self.scale());
    let x = self.pointer.x.get();
    let y = self.pointer.y.get();
    let horizontal = if x < t::EDGE_GRIP {
      -1
    } else if x >= size.width - t::EDGE_GRIP {
      1
    } else {
      0
    };
    let vertical = if y < t::EDGE_GRIP {
      -1
    } else if y >= size.height - t::EDGE_GRIP {
      1
    } else {
      0
    };
    Some(match (horizontal, vertical) {
      (-1, -1) => ResizeDirection::NorthWest,
      (0, -1) => ResizeDirection::North,
      (1, -1) => ResizeDirection::NorthEast,
      (-1, 0) => ResizeDirection::West,
      (1, 0) => ResizeDirection::East,
      (-1, 1) => ResizeDirection::SouthWest,
      (0, 1) => ResizeDirection::South,
      (1, 1) => ResizeDirection::SouthEast,
      _ => return None,
    })
  }
}

fn resize_cursor(direction: ResizeDirection) -> CursorIcon {
  match direction {
    ResizeDirection::North | ResizeDirection::South => CursorIcon::NsResize,
    ResizeDirection::West | ResizeDirection::East => CursorIcon::EwResize,
    ResizeDirection::NorthEast | ResizeDirection::SouthWest => CursorIcon::NeswResize,
    ResizeDirection::NorthWest | ResizeDirection::SouthEast => CursorIcon::NwseResize,
  }
}

fn cursor_icon(hint: CursorHint) -> CursorIcon {
  match hint {
    CursorHint::Pointer => CursorIcon::Pointer,
    CursorHint::Text => CursorIcon::Text,
    _ => CursorIcon::Default,
  }
}
