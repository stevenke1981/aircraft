//! Offscreen Stage rendering on the viewport worker. Colors cross the worker
//! boundary as sRGB RGBA, with lighting and blending in linear color on the GPU.

mod assets;
mod capture;
mod mesh;
mod resources;

use std::mem::size_of;
use std::ops::Range;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use artcraft_stage::PrimitiveKind;
use artcraft_stage::asset::DecodedAsset;
use bytemuck::{Pod, Zeroable};

use assets::{AssetFrame, AssetRenderer};
use mesh::{Mesh, MeshInstance, SHAPES};
use resources::{OutputTargets, Pipelines, Targets};

pub(super) use capture::{CapturePixels, CaptureRenderError};

const READBACK_TIMEOUT: Duration = Duration::from_secs(2);
const INITIAL_UPLOAD_BYTES: u64 = 2048;
const OVERLAY_ATTRIBUTES: [wgpu::VertexAttribute; 2] = wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x4];
const OVERLAY_LAYOUT: [wgpu::VertexBufferLayout<'static>; 1] = [wgpu::VertexBufferLayout {
  array_stride: size_of::<OverlayVertex>() as u64,
  step_mode: wgpu::VertexStepMode::Vertex,
  attributes: &OVERLAY_ATTRIBUTES,
}];

#[derive(Clone)]
pub struct RenderInput {
  pub width: u32,
  pub height: u32,
  /// Column-major matrix with WGPU's 0..1 clip-space depth.
  pub view_projection: [[f32; 4]; 4],
  pub eye: [f32; 3],
  pub objects: Vec<RenderObject>,
  pub assets: Vec<RenderAsset>,
  pub overlays: Vec<OverlayVertex>,
  pub palette: ViewportPalette,
}

#[derive(Clone, Copy, Debug)]
pub struct RenderObject {
  pub shape: PrimitiveKind,
  pub matrix: [[f32; 4]; 4],
  pub color: [f32; 4],
  pub selected: bool,
}

#[derive(Clone)]
pub struct RenderAsset {
  /// The host assigns a new key each time it decodes an asset.
  pub key: u64,
  pub asset: Arc<DecodedAsset>,
  pub matrix: [[f32; 4]; 4],
  pub selected: bool,
  pub maybe_color: Option<[f32; 4]>,
  pub maybe_metallic: Option<f32>,
}

#[derive(Clone, Copy, Debug, Pod, Zeroable)]
#[repr(C)]
pub struct OverlayVertex {
  /// The overlay triangle list uses NDC with +Y at the top of the viewport.
  pub position: [f32; 2],
  pub color: [f32; 4],
}

#[derive(Clone, Copy, Debug)]
pub struct ViewportPalette {
  pub background: [f32; 4],
  pub grid: [f32; 4],
  pub major_grid: [f32; 4],
  pub outline: [f32; 4],
}

pub struct Pixels {
  pub width: u32,
  pub height: u32,
  pub bytes: Vec<u8>,
  /// Submit-to-unmap elapsed time, including the draws before the pixel copy.
  pub readback: Duration,
  pub elapsed: Duration,
  pub asset_issues: Vec<AssetRenderIssue>,
  pub asset_issue_count: usize,
}

pub struct AssetRenderIssue {
  pub key: u64,
  pub message: String,
}

pub struct Renderer {
  device: wgpu::Device,
  queue: wgpu::Queue,
  adapter_info: wgpu::AdapterInfo,
  problem: Arc<Mutex<Option<String>>>,
  samples: u32,
  pipelines: Pipelines,
  uniform: wgpu::Buffer,
  scene_group: wgpu::BindGroup,
  meshes: [Mesh; SHAPES.len()],
  instances: Vec<MeshInstance>,
  instance_buffer: VertexUpload,
  overlay_vertices: Vec<OverlayVertex>,
  overlay_buffer: VertexUpload,
  maybe_targets: Option<Targets>,
  maybe_asset_renderer: Option<AssetRenderer>,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct SceneUniform {
  view_projection: [[f32; 4]; 4],
  eye: [f32; 4],
  grid: [f32; 4],
  major_grid: [f32; 4],
  outline: [f32; 4],
}

#[derive(Default)]
struct DrawRange {
  all: Range<u32>,
  selected: Range<u32>,
}

struct SceneFrame {
  objects: [DrawRange; SHAPES.len()],
  assets: AssetFrame,
}

struct VertexUpload {
  buffer: wgpu::Buffer,
  capacity: u64,
  label: &'static str,
}

impl Renderer {
  pub fn new() -> Result<Self, String> {
    let instance = wgpu::Instance::new(
      wgpu::InstanceDescriptor {
        backends: wgpu::Backends::PRIMARY | wgpu::Backends::GL,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
      }
      .with_env(),
    );
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
      power_preference: wgpu::PowerPreference::HighPerformance,
      ..Default::default()
    }))
    .map_err(|error| format!("Stage could not find a graphics adapter. {error}"))?;
    let adapter_limits = adapter.limits();
    let max_non_sampler_bindings = adapter_limits.max_non_sampler_bindings;
    let mut limits = wgpu::Limits::downlevel_webgl2_defaults()
      .using_resolution(adapter_limits.clone())
      .using_alignment(adapter_limits);
    limits.max_non_sampler_bindings = limits.max_non_sampler_bindings.min(max_non_sampler_bindings);
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
      label: Some("ArtCraft Stage offscreen device"),
      required_limits: limits,
      ..Default::default()
    }))
    .map_err(|error| format!("Stage could not start the graphics device. {error}"))?;

    let problem = Arc::new(Mutex::new(None));
    let validation_problem = Arc::clone(&problem);
    device.on_uncaptured_error(Arc::new(move |error: wgpu::Error| {
      record_gpu_problem(&validation_problem, format!("Stage graphics error. {error}"));
    }));
    let device_problem = Arc::clone(&problem);
    device.set_device_lost_callback(move |reason, description| {
      if reason != wgpu::DeviceLostReason::Destroyed {
        record_gpu_problem(&device_problem, format!("Stage lost its graphics device. {description}"));
      }
    });

    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let samples = Pipelines::sample_count(&adapter);
    let pipelines = Pipelines::new(&device, samples);
    let uniform = device.create_buffer(&wgpu::BufferDescriptor {
      label: Some("Stage scene uniforms"),
      size: size_of::<SceneUniform>() as u64,
      usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
      mapped_at_creation: false,
    });
    let scene_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
      label: Some("Stage scene bind group"),
      layout: &pipelines.scene_layout,
      entries: &[wgpu::BindGroupEntry { binding: 0, resource: uniform.as_entire_binding() }],
    });
    let meshes = Mesh::primitives(&device);
    let instance_buffer = VertexUpload::new(&device, "Stage instance upload", INITIAL_UPLOAD_BYTES);
    let overlay_buffer = VertexUpload::new(&device, "Stage overlay upload", INITIAL_UPLOAD_BYTES);
    if let Some(error) = pollster::block_on(scope.pop()) {
      return Err(format!("Stage could not initialize the graphics pipelines. {error}"));
    }
    let renderer = Self {
      device,
      queue,
      adapter_info: adapter.get_info(),
      problem,
      samples,
      pipelines,
      uniform,
      scene_group,
      meshes,
      instances: Vec::new(),
      instance_buffer,
      overlay_vertices: Vec::new(),
      overlay_buffer,
      maybe_targets: None,
      maybe_asset_renderer: None,
    };
    renderer.check_gpu()?;
    let info = &renderer.adapter_info;
    log::info!("Stage viewport uses {} ({:?}, {:?}, {}× MSAA)", info.name, info.backend, info.device_type, samples);
    Ok(renderer)
  }

  /// Render and wait for pixel readback on the Stage worker thread.
  pub fn render(&mut self, input: &RenderInput) -> Result<Pixels, String> {
    let start = Instant::now();
    let scene = self.prepare_scene(input, true)?;
    let overlay_count = self.prepare_overlay(&input.overlays)?;
    if self
      .maybe_targets
      .as_ref()
      .is_none_or(|targets| targets.output.size.width != input.width || targets.output.size.height != input.height)
    {
      self.maybe_targets =
        Some(Targets::new(&self.device, &self.pipelines.selection_layout, input.width, input.height, self.samples)?);
    }
    let Some(targets) = &self.maybe_targets else {
      return Err("Stage could not allocate its viewport targets.".into());
    };
    self.check_gpu()?;
    let command_buffer = self.encode_viewport(targets, input.palette.background, &scene, overlay_count);
    self.check_gpu()?;
    let readback_start = Instant::now();
    let submission = self.queue.submit([command_buffer]);
    let bytes = read_pixels(&self.device, &targets.output, submission);
    self.check_gpu()?;
    let bytes = bytes?;
    Ok(Pixels {
      width: input.width,
      height: input.height,
      bytes,
      readback: readback_start.elapsed(),
      elapsed: start.elapsed(),
      asset_issues: scene.assets.issues,
      asset_issue_count: scene.assets.issue_count,
    })
  }

  fn prepare_scene(&mut self, input: &RenderInput, include_selection: bool) -> Result<SceneFrame, String> {
    self.check_gpu()?;
    if !input.view_projection.iter().flatten().chain(&input.eye).all(|component| component.is_finite()) {
      return Err("The Stage camera exceeds the graphics precision range.".into());
    }
    let objects = self.prepare_objects(&input.objects, include_selection)?;
    if !input.assets.is_empty() && self.maybe_asset_renderer.is_none() {
      self.maybe_asset_renderer =
        Some(AssetRenderer::new(&self.device, &self.queue, &self.pipelines.scene_layout, self.samples)?);
    }
    let assets = match &mut self.maybe_asset_renderer {
      Some(renderer) => renderer.prepare(&self.device, &self.queue, &input.assets, include_selection)?,
      None => AssetFrame::default(),
    };
    let [eye_x, eye_y, eye_z] = input.eye;
    let uniform = SceneUniform {
      view_projection: input.view_projection,
      eye: [eye_x, eye_y, eye_z, 0.0],
      grid: linear_color(input.palette.grid),
      major_grid: linear_color(input.palette.major_grid),
      outline: linear_color(input.palette.outline),
    };
    self.queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&uniform));
    self.check_gpu()?;
    Ok(SceneFrame { objects, assets })
  }

  fn prepare_objects(
    &mut self,
    objects: &[RenderObject],
    include_selection: bool,
  ) -> Result<[DrawRange; SHAPES.len()], String> {
    u32::try_from(objects.len()).map_err(|_| "Too many Stage objects to render.")?;
    self.instances.clear();
    self
      .instances
      .try_reserve(objects.len())
      .map_err(|_| "Stage could not allocate its object buffer.")?;
    let mut ranges: [DrawRange; SHAPES.len()] = std::array::from_fn(|_| DrawRange::default());
    for (shape, range) in SHAPES.into_iter().zip(&mut ranges) {
      let start = self.instances.len() as u32;
      for selected in [true, false] {
        for object in objects
          .iter()
          .filter(|object| object.shape == shape && (object.selected && include_selection) == selected)
        {
          if !object.matrix.iter().flatten().all(|component| component.is_finite()) {
            return Err("A Stage object transform exceeds the graphics precision range.".into());
          }
          self.instances.push(MeshInstance::new(object));
        }
        if selected {
          range.selected = start..self.instances.len() as u32;
        }
      }
      range.all = start..self.instances.len() as u32;
    }
    self.instance_buffer.write(&self.device, &self.queue, bytemuck::cast_slice(&self.instances))?;
    Ok(ranges)
  }

  fn prepare_overlay(&mut self, vertices: &[OverlayVertex]) -> Result<u32, String> {
    let count = u32::try_from(vertices.len()).map_err(|_| "The Stage gizmo overlay is too large.")?;
    if !count.is_multiple_of(3) || !vertices.iter().flat_map(|vertex| vertex.position).all(f32::is_finite) {
      return Err("The Stage gizmo overlay has invalid vertices.".into());
    }
    self.overlay_vertices.clear();
    self
      .overlay_vertices
      .try_reserve(vertices.len())
      .map_err(|_| "Stage could not allocate its gizmo buffer.")?;
    self.overlay_vertices.extend(
      vertices
        .iter()
        .map(|vertex| OverlayVertex { position: vertex.position, color: linear_color(vertex.color) }),
    );
    self.overlay_buffer.write(&self.device, &self.queue, bytemuck::cast_slice(&self.overlay_vertices))?;
    Ok(count)
  }

  fn encode_viewport(
    &self,
    targets: &Targets,
    background: [f32; 4],
    scene: &SceneFrame,
    overlay_count: u32,
  ) -> wgpu::CommandBuffer {
    let mut encoder = self
      .device
      .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("Stage viewport frame") });
    self.draw_scene(&mut encoder, targets.mesh_attachment(clear_color(background)), &targets.output.depth, scene);
    {
      let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("Stage depth-tested grid"),
        color_attachments: &[Some(targets.grid_attachment())],
        depth_stencil_attachment: Some(depth_attachment(&targets.output.depth, wgpu::LoadOp::Load)),
        ..Default::default()
      });
      pass.set_pipeline(&self.pipelines.grid);
      pass.set_bind_group(0, &self.scene_group, &[]);
      pass.draw(0..6, 0..1);
    }
    let has_selection = scene.objects.iter().any(|range| !range.selected.is_empty()) || scene.assets.has_selection();
    if has_selection {
      let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("Stage visible selection mask"),
        color_attachments: &[Some(targets.selection_attachment())],
        depth_stencil_attachment: Some(depth_attachment(&targets.output.depth, wgpu::LoadOp::Load)),
        ..Default::default()
      });
      pass.set_pipeline(&self.pipelines.selection);
      pass.set_bind_group(0, &self.scene_group, &[]);
      pass.set_vertex_buffer(1, self.instance_buffer.buffer.slice(..));
      for (mesh, range) in self.meshes.iter().zip(&scene.objects) {
        mesh.draw(&mut pass, range.selected.clone());
      }
      if let Some(renderer) = &self.maybe_asset_renderer {
        renderer.draw(&mut pass, &scene.assets, true);
      }
      drop(pass);
      let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("Stage selection outline"),
        color_attachments: &[Some(targets.composite_attachment())],
        ..Default::default()
      });
      pass.set_pipeline(&self.pipelines.outline);
      pass.set_bind_group(0, &self.scene_group, &[]);
      pass.set_bind_group(1, &targets.selection_group, &[]);
      pass.draw(0..3, 0..1);
    }
    if overlay_count > 0 {
      let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("Stage gizmo overlay"),
        color_attachments: &[Some(targets.composite_attachment())],
        ..Default::default()
      });
      pass.set_pipeline(&self.pipelines.overlays);
      pass.set_vertex_buffer(0, self.overlay_buffer.buffer.slice(..));
      pass.draw(0..overlay_count, 0..1);
    }
    targets.output.copy_to_readback(&mut encoder);
    encoder.finish()
  }

  fn draw_scene(
    &self,
    encoder: &mut wgpu::CommandEncoder,
    attachment: wgpu::RenderPassColorAttachment<'_>,
    depth: &wgpu::TextureView,
    scene: &SceneFrame,
  ) {
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
      label: Some("Stage lit meshes"),
      color_attachments: &[Some(attachment)],
      depth_stencil_attachment: Some(depth_attachment(depth, wgpu::LoadOp::Clear(1.0))),
      ..Default::default()
    });
    pass.set_pipeline(&self.pipelines.meshes);
    pass.set_bind_group(0, &self.scene_group, &[]);
    pass.set_vertex_buffer(1, self.instance_buffer.buffer.slice(..));
    for (mesh, range) in self.meshes.iter().zip(&scene.objects) {
      mesh.draw(&mut pass, range.all.clone());
    }
    if let Some(renderer) = &self.maybe_asset_renderer {
      renderer.draw(&mut pass, &scene.assets, false);
    }
  }

  fn check_gpu(&self) -> Result<(), String> {
    let problem = self.problem.lock().map_err(|_| "Stage graphics status is unavailable.")?;
    match &*problem {
      Some(problem) => Err(problem.clone()),
      None => Ok(()),
    }
  }
}

impl VertexUpload {
  fn new(device: &wgpu::Device, label: &'static str, capacity: u64) -> Self {
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
      label: Some(label),
      size: capacity,
      usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
      mapped_at_creation: false,
    });
    Self { buffer, capacity, label }
  }

  fn write(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, bytes: &[u8]) -> Result<(), String> {
    if bytes.is_empty() {
      return Ok(());
    }
    let size = bytes.len() as u64;
    let limit = device.limits().max_buffer_size;
    if size > limit {
      return Err(format!("{} exceeds the graphics device buffer limit.", self.label));
    }
    if size > self.capacity {
      let capacity = size.checked_next_power_of_two().unwrap_or(limit).min(limit);
      *self = Self::new(device, self.label, capacity);
    }
    queue.write_buffer(&self.buffer, 0, bytes);
    Ok(())
  }
}

fn read_pixels(
  device: &wgpu::Device,
  targets: &OutputTargets,
  submission: wgpu::SubmissionIndex,
) -> Result<Vec<u8>, String> {
  let (send, receive) = mpsc::sync_channel(1);
  let slice = targets.readback.slice(..);
  slice.map_async(wgpu::MapMode::Read, move |result| {
    let _ = send.send(result);
  });
  let mapped = device
    .poll(wgpu::PollType::Wait { submission_index: Some(submission), timeout: Some(READBACK_TIMEOUT) })
    .map_err(|error| format!("Stage pixel readback did not finish. {error}"))
    .and_then(|_| {
      receive
        .try_recv()
        .map_err(|error| format!("Stage pixel readback did not complete its mapping. {error}"))
    })
    .and_then(|result| result.map_err(|error| format!("Stage could not map the rendered pixels. {error}")));
  let bytes = mapped.and_then(|()| {
    let rows = slice.get_mapped_range();
    let row_bytes = targets.row_bytes as usize;
    let mut bytes = Vec::new();
    bytes
      .try_reserve_exact(row_bytes * targets.size.height as usize)
      .map_err(|_| "Stage could not allocate the rendered pixels.")?;
    for row in rows.chunks_exact(targets.padded_row_bytes as usize) {
      bytes.extend_from_slice(&row[..row_bytes]);
    }
    Ok(bytes)
  });
  targets.readback.unmap();
  bytes
}

fn clear_color(background: [f32; 4]) -> wgpu::Color {
  let [r, g, b, a] = linear_color(background).map(f64::from);
  wgpu::Color { r, g, b, a }
}

fn depth_attachment(view: &wgpu::TextureView, load: wgpu::LoadOp<f32>) -> wgpu::RenderPassDepthStencilAttachment<'_> {
  wgpu::RenderPassDepthStencilAttachment {
    view,
    depth_ops: Some(wgpu::Operations { load, store: wgpu::StoreOp::Store }),
    stencil_ops: None,
  }
}

fn linear_color([red, green, blue, alpha]: [f32; 4]) -> [f32; 4] {
  let unit = |value: f32| if value.is_finite() { value.clamp(0.0, 1.0) } else { 0.0 };
  let linear = |value: f32| {
    let value = unit(value);
    if value <= 0.04045 { value / 12.92 } else { ((value + 0.055) / 1.055).powf(2.4) }
  };
  [linear(red), linear(green), linear(blue), unit(alpha)]
}

fn record_gpu_problem(problem: &Mutex<Option<String>>, description: String) {
  if let Ok(mut slot) = problem.lock() {
    slot.get_or_insert(description);
  }
}
