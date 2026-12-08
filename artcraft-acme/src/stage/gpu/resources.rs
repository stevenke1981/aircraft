use std::mem::size_of;
use std::num::NonZeroU64;

use super::mesh::MESH_LAYOUT;
use super::{OVERLAY_LAYOUT, SceneUniform};

pub(super) const COLOR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth24Plus;
pub(super) const SELECTION: wgpu::TextureFormat = wgpu::TextureFormat::R8Unorm;

pub(super) struct Pipelines {
  pub(super) scene_layout: wgpu::BindGroupLayout,
  pub(super) selection_layout: wgpu::BindGroupLayout,
  pub(super) meshes: wgpu::RenderPipeline,
  pub(super) grid: wgpu::RenderPipeline,
  pub(super) selection: wgpu::RenderPipeline,
  pub(super) outline: wgpu::RenderPipeline,
  pub(super) overlays: wgpu::RenderPipeline,
}

pub(super) struct Targets {
  pub(super) output: OutputTargets,
  pub(super) selection_group: wgpu::BindGroup,
  selection: wgpu::TextureView,
  maybe_selection_msaa: Option<wgpu::TextureView>,
}

pub(super) struct OutputTargets {
  pub(super) size: wgpu::Extent3d,
  pub(super) depth: wgpu::TextureView,
  pub(super) readback: wgpu::Buffer,
  pub(super) row_bytes: u32,
  pub(super) padded_row_bytes: u32,
  color: wgpu::Texture,
  color_view: wgpu::TextureView,
  maybe_color_msaa: Option<wgpu::TextureView>,
}

pub(super) struct PipelineSpec<'a> {
  pub(super) label: &'static str,
  pub(super) vertex: &'static str,
  pub(super) fragment: &'static str,
  pub(super) layout: Option<&'a wgpu::PipelineLayout>,
  pub(super) buffers: &'a [wgpu::VertexBufferLayout<'a>],
  pub(super) format: wgpu::TextureFormat,
  pub(super) blend: Option<wgpu::BlendState>,
  pub(super) depth: Option<wgpu::DepthStencilState>,
  pub(super) samples: u32,
}

impl Pipelines {
  pub(super) fn new(device: &wgpu::Device, samples: u32) -> Self {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
      label: Some("Stage shaders"),
      source: wgpu::ShaderSource::Wgsl(include_str!("stage.wgsl").into()),
    });
    let scene_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
      label: Some("Stage uniform layout"),
      entries: &[wgpu::BindGroupLayoutEntry {
        binding: 0,
        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
        ty: wgpu::BindingType::Buffer {
          ty: wgpu::BufferBindingType::Uniform,
          has_dynamic_offset: false,
          min_binding_size: NonZeroU64::new(size_of::<SceneUniform>() as u64),
        },
        count: None,
      }],
    });
    let selection_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
      label: Some("Stage selection mask layout"),
      entries: &[wgpu::BindGroupLayoutEntry {
        binding: 0,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
          sample_type: wgpu::TextureSampleType::Float { filterable: false },
          view_dimension: wgpu::TextureViewDimension::D2,
          multisampled: false,
        },
        count: None,
      }],
    });
    let scene_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
      label: Some("Stage scene pipeline layout"),
      bind_group_layouts: &[Some(&scene_layout)],
      immediate_size: 0,
    });
    let outline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
      label: Some("Stage outline pipeline layout"),
      bind_group_layouts: &[Some(&scene_layout), Some(&selection_layout)],
      immediate_size: 0,
    });
    let meshes = pipeline(
      device,
      &shader,
      PipelineSpec {
        label: "Stage lit meshes",
        vertex: "mesh_vertex",
        fragment: "lit_fragment",
        layout: Some(&scene_pipeline_layout),
        buffers: &MESH_LAYOUT,
        format: COLOR,
        blend: None,
        depth: Some(depth_state(true, wgpu::CompareFunction::Less)),
        samples,
      },
    );
    let grid = pipeline(
      device,
      &shader,
      PipelineSpec {
        label: "Stage world grid",
        vertex: "grid_vertex",
        fragment: "grid_fragment",
        layout: Some(&scene_pipeline_layout),
        buffers: &[],
        format: COLOR,
        blend: Some(wgpu::BlendState::ALPHA_BLENDING),
        depth: Some(depth_state(false, wgpu::CompareFunction::Less)),
        samples,
      },
    );
    let selection = pipeline(
      device,
      &shader,
      PipelineSpec {
        label: "Stage selected surface mask",
        vertex: "mesh_vertex",
        fragment: "mask_fragment",
        layout: Some(&scene_pipeline_layout),
        buffers: &MESH_LAYOUT,
        format: SELECTION,
        blend: None,
        depth: Some(depth_state(false, wgpu::CompareFunction::LessEqual)),
        samples,
      },
    );
    let outline = pipeline(
      device,
      &shader,
      PipelineSpec {
        label: "Stage selection outline",
        vertex: "outline_vertex",
        fragment: "outline_fragment",
        layout: Some(&outline_layout),
        buffers: &[],
        format: COLOR,
        blend: Some(wgpu::BlendState::ALPHA_BLENDING),
        depth: None,
        samples: 1,
      },
    );
    let overlays = pipeline(
      device,
      &shader,
      PipelineSpec {
        label: "Stage gizmo overlay",
        vertex: "overlay_vertex",
        fragment: "overlay_fragment",
        layout: None,
        buffers: &OVERLAY_LAYOUT,
        format: COLOR,
        blend: Some(wgpu::BlendState::ALPHA_BLENDING),
        depth: None,
        samples: 1,
      },
    );
    Self { scene_layout, selection_layout, meshes, grid, selection, outline, overlays }
  }

  pub(super) fn sample_count(adapter: &wgpu::Adapter) -> u32 {
    let flags = |format| adapter.get_texture_format_features(format).flags;
    let supports_resolve = |format| {
      let features = flags(format);
      features.sample_count_supported(4) && features.contains(wgpu::TextureFormatFeatureFlags::MULTISAMPLE_RESOLVE)
    };
    if supports_resolve(COLOR) && supports_resolve(SELECTION) && flags(DEPTH).sample_count_supported(4) {
      4
    } else {
      1
    }
  }
}

impl Targets {
  pub(super) fn new(
    device: &wgpu::Device,
    selection_layout: &wgpu::BindGroupLayout,
    width: u32,
    height: u32,
    samples: u32,
  ) -> Result<Self, String> {
    let output = OutputTargets::new(device, width, height, samples)?;
    let size = output.size;
    let render = wgpu::TextureUsages::RENDER_ATTACHMENT;
    let selection =
      texture(device, "Stage selection mask", size, SELECTION, 1, render | wgpu::TextureUsages::TEXTURE_BINDING)
        .create_view(&Default::default());
    let maybe_selection_msaa = (samples > 1).then(|| {
      texture(device, "Stage multisampled mask", size, SELECTION, samples, render).create_view(&Default::default())
    });
    let selection_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
      label: Some("Stage selection mask texture"),
      layout: selection_layout,
      entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&selection) }],
    });
    Ok(Self { output, selection_group, selection, maybe_selection_msaa })
  }

  pub(super) fn mesh_attachment(&self, clear: wgpu::Color) -> wgpu::RenderPassColorAttachment<'_> {
    let draw_view = self.output.maybe_color_msaa.as_ref().unwrap_or(&self.output.color_view);
    attachment(draw_view, None, wgpu::LoadOp::Clear(clear))
  }

  pub(super) fn grid_attachment(&self) -> wgpu::RenderPassColorAttachment<'_> {
    attachment(&self.output.color_view, self.output.maybe_color_msaa.as_ref(), wgpu::LoadOp::Load)
  }

  pub(super) fn selection_attachment(&self) -> wgpu::RenderPassColorAttachment<'_> {
    attachment(&self.selection, self.maybe_selection_msaa.as_ref(), wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT))
  }

  pub(super) fn composite_attachment(&self) -> wgpu::RenderPassColorAttachment<'_> {
    attachment(&self.output.color_view, None, wgpu::LoadOp::Load)
  }
}

impl OutputTargets {
  pub(super) fn new(device: &wgpu::Device, width: u32, height: u32, samples: u32) -> Result<Self, String> {
    let limits = device.limits();
    if width == 0 || height == 0 || width.max(height) > limits.max_texture_dimension_2d {
      return Err(format!("The Stage target size {width}×{height} is outside the graphics device limits."));
    }
    let row_bytes = width * 4;
    let alignment = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let padded_row_bytes = row_bytes.div_ceil(alignment) * alignment;
    let readback_size = u64::from(padded_row_bytes) * u64::from(height);
    if readback_size > limits.max_buffer_size || usize::try_from(readback_size).is_err() {
      return Err("The Stage target is too large for pixel readback.".into());
    }
    let size = wgpu::Extent3d { width, height, depth_or_array_layers: 1 };
    let render = wgpu::TextureUsages::RENDER_ATTACHMENT;
    let color = texture(device, "Stage color", size, COLOR, 1, render | wgpu::TextureUsages::COPY_SRC);
    let color_view = color.create_view(&wgpu::TextureViewDescriptor::default());
    let depth = texture(device, "Stage depth", size, DEPTH, samples, render).create_view(&Default::default());
    let maybe_color_msaa = (samples > 1).then(|| {
      texture(device, "Stage multisampled color", size, COLOR, samples, render).create_view(&Default::default())
    });
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
      label: Some("Stage RGBA readback"),
      size: readback_size,
      usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
      mapped_at_creation: false,
    });
    Ok(Self { size, color, color_view, depth, readback, row_bytes, padded_row_bytes, maybe_color_msaa })
  }

  pub(super) fn resolve_mesh_attachment(&self, clear: wgpu::Color) -> wgpu::RenderPassColorAttachment<'_> {
    attachment(&self.color_view, self.maybe_color_msaa.as_ref(), wgpu::LoadOp::Clear(clear))
  }

  pub(super) fn copy_to_readback(&self, encoder: &mut wgpu::CommandEncoder) {
    encoder.copy_texture_to_buffer(
      self.color.as_image_copy(),
      wgpu::TexelCopyBufferInfo {
        buffer: &self.readback,
        layout: wgpu::TexelCopyBufferLayout {
          offset: 0,
          bytes_per_row: Some(self.padded_row_bytes),
          rows_per_image: Some(self.size.height),
        },
      },
      self.size,
    );
  }

  pub(super) fn estimated_bytes(&self, samples: u32) -> u64 {
    let pixels = u64::from(self.size.width) * u64::from(self.size.height);
    let color_samples = if self.maybe_color_msaa.is_some() { u64::from(samples) + 1 } else { 1 };
    let color_and_depth = 4 * pixels * (color_samples + u64::from(samples));
    color_and_depth + u64::from(self.padded_row_bytes) * u64::from(self.size.height)
  }
}

pub(super) fn pipeline(
  device: &wgpu::Device,
  shader: &wgpu::ShaderModule,
  spec: PipelineSpec<'_>,
) -> wgpu::RenderPipeline {
  device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
    label: Some(spec.label),
    layout: spec.layout,
    vertex: wgpu::VertexState {
      module: shader,
      entry_point: Some(spec.vertex),
      compilation_options: Default::default(),
      buffers: spec.buffers,
    },
    primitive: wgpu::PrimitiveState::default(),
    depth_stencil: spec.depth,
    multisample: wgpu::MultisampleState { count: spec.samples, ..Default::default() },
    fragment: Some(wgpu::FragmentState {
      module: shader,
      entry_point: Some(spec.fragment),
      compilation_options: Default::default(),
      targets: &[Some(wgpu::ColorTargetState {
        format: spec.format,
        blend: spec.blend,
        write_mask: wgpu::ColorWrites::ALL,
      })],
    }),
    multiview_mask: None,
    cache: None,
  })
}

fn texture(
  device: &wgpu::Device,
  label: &str,
  size: wgpu::Extent3d,
  format: wgpu::TextureFormat,
  samples: u32,
  usage: wgpu::TextureUsages,
) -> wgpu::Texture {
  device.create_texture(&wgpu::TextureDescriptor {
    label: Some(label),
    size,
    format,
    mip_level_count: 1,
    sample_count: samples,
    dimension: wgpu::TextureDimension::D2,
    usage,
    view_formats: &[],
  })
}

fn attachment<'a>(
  resolved: &'a wgpu::TextureView,
  maybe_msaa: Option<&'a wgpu::TextureView>,
  load: wgpu::LoadOp<wgpu::Color>,
) -> wgpu::RenderPassColorAttachment<'a> {
  wgpu::RenderPassColorAttachment {
    view: maybe_msaa.unwrap_or(resolved),
    depth_slice: None,
    resolve_target: maybe_msaa.map(|_| resolved),
    ops: wgpu::Operations {
      load,
      store: if maybe_msaa.is_some() { wgpu::StoreOp::Discard } else { wgpu::StoreOp::Store },
    },
  }
}

pub(super) fn depth_state(writes: bool, compare: wgpu::CompareFunction) -> wgpu::DepthStencilState {
  wgpu::DepthStencilState {
    format: DEPTH,
    depth_write_enabled: Some(writes),
    depth_compare: Some(compare),
    stencil: wgpu::StencilState::default(),
    bias: wgpu::DepthBiasState::default(),
  }
}
