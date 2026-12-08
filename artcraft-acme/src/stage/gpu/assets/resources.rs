use std::collections::{BTreeSet, HashMap};
use std::mem::size_of;
use std::num::NonZeroU64;
use std::ops::Range;

use artcraft_stage::asset::{AssetMaterial, AssetMesh, AssetTexture, AssetVertex, DecodedAsset};
use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;

use super::AssetInstance;
use super::super::resources::{COLOR, PipelineSpec, SELECTION, depth_state, pipeline};

const VERTEX_ATTRIBUTES: [wgpu::VertexAttribute; 4] =
  wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x2, 3 => Float32x4];
const INSTANCE_ATTRIBUTES: [wgpu::VertexAttribute; 9] = wgpu::vertex_attr_array![
  4 => Float32x4, 5 => Float32x4, 6 => Float32x4, 7 => Float32x4,
  8 => Float32x3, 9 => Float32x3, 10 => Float32x3, 11 => Float32x4, 12 => Float32x3
];
const ASSET_LAYOUT: [wgpu::VertexBufferLayout<'static>; 2] = [
  wgpu::VertexBufferLayout {
    array_stride: size_of::<Vertex>() as u64,
    step_mode: wgpu::VertexStepMode::Vertex,
    attributes: &VERTEX_ATTRIBUTES,
  },
  wgpu::VertexBufferLayout {
    array_stride: size_of::<AssetInstance>() as u64,
    step_mode: wgpu::VertexStepMode::Instance,
    attributes: &INSTANCE_ATTRIBUTES,
  },
];

pub(super) struct AssetResources {
  pub(super) lit: wgpu::RenderPipeline,
  pub(super) selection: wgpu::RenderPipeline,
  material_layout: wgpu::BindGroupLayout,
  material_sampler: wgpu::Sampler,
  white: wgpu::TextureView,
  mips: MipPipelines,
}

pub(super) struct UploadPlan {
  pub(super) bytes: u64,
  materials: BTreeSet<usize>,
  textures: BTreeSet<TextureKey>,
}

pub(super) struct GpuAsset {
  meshes: Vec<GpuMesh>,
  materials: HashMap<usize, wgpu::BindGroup>,
}

struct GpuMesh {
  vertex: wgpu::Buffer,
  index: wgpu::Buffer,
  index_count: u32,
  material: usize,
}

struct MipPipelines {
  layout: wgpu::BindGroupLayout,
  sampler: wgpu::Sampler,
  linear: wgpu::RenderPipeline,
  srgb: wgpu::RenderPipeline,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct TextureKey {
  index: usize,
  srgb: bool,
}

#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
struct MaterialUniform {
  base_color: [f32; 4],
  surface: [f32; 4],
  flags: [f32; 4],
}

#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
struct Vertex {
  position: [f32; 3],
  normal: [f32; 3],
  uv: [f32; 2],
  tangent: [f32; 4],
}

impl AssetResources {
  pub(super) fn new(device: &wgpu::Device, queue: &wgpu::Queue, scene: &wgpu::BindGroupLayout, samples: u32) -> Self {
    let material_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
      label: Some("Stage glTF material layout"),
      entries: &[
        fragment_entry(
          0,
          wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: NonZeroU64::new(size_of::<MaterialUniform>() as u64),
          },
        ),
        fragment_entry(1, wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering)),
        fragment_entry(2, texture_binding()),
        fragment_entry(3, texture_binding()),
        fragment_entry(4, texture_binding()),
      ],
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
      label: Some("Stage glTF pipeline layout"),
      bind_group_layouts: &[Some(scene), Some(&material_layout)],
      immediate_size: 0,
    });
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
      label: Some("Stage glTF shader"),
      source: wgpu::ShaderSource::Wgsl(include_str!("../asset.wgsl").into()),
    });
    let lit = pipeline(
      device,
      &shader,
      PipelineSpec {
        label: "Stage lit glTF",
        vertex: "asset_vertex",
        fragment: "asset_lit",
        layout: Some(&layout),
        format: COLOR,
        buffers: &ASSET_LAYOUT,
        blend: None,
        depth: Some(depth_state(true, wgpu::CompareFunction::Less)),
        samples,
      },
    );
    let selection = pipeline(
      device,
      &shader,
      PipelineSpec {
        label: "Stage selected glTF",
        vertex: "asset_vertex",
        fragment: "asset_mask",
        layout: Some(&layout),
        format: SELECTION,
        buffers: &ASSET_LAYOUT,
        blend: None,
        depth: Some(depth_state(false, wgpu::CompareFunction::LessEqual)),
        samples,
      },
    );
    let repeat = wgpu::AddressMode::Repeat;
    let material_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
      label: Some("Stage glTF material sampler"),
      address_mode_u: repeat,
      address_mode_v: repeat,
      mag_filter: wgpu::FilterMode::Linear,
      min_filter: wgpu::FilterMode::Linear,
      mipmap_filter: wgpu::MipmapFilterMode::Linear,
      ..Default::default()
    });
    let mips = MipPipelines::new(device);
    let white = rgba_texture(device, 1, 1, wgpu::TextureFormat::Rgba8Unorm);
    write_rgba(queue, &white, 1, 1, &[255; 4]);
    let white = white.create_view(&Default::default());
    Self { lit, selection, material_layout, material_sampler, white, mips }
  }

  pub(super) fn upload(
    &self,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    encoder: &mut wgpu::CommandEncoder,
    asset: &DecodedAsset,
    plan: &UploadPlan,
  ) -> GpuAsset {
    let views: HashMap<_, _> = plan
      .textures
      .iter()
      .filter_map(|&key| {
        let source = asset.textures.get(key.index)?;
        let view = self.upload_texture(device, queue, encoder, source, key.srgb);
        Some((key, view))
      })
      .collect();
    let materials = plan
      .materials
      .iter()
      .filter_map(|&index| {
        let source = asset.materials.get(index)?;
        Some((index, self.upload_material(device, source, &views)))
      })
      .collect();
    let meshes = asset.meshes.iter().map(|mesh| GpuMesh::new(device, mesh)).collect();
    // Each bind group retains its texture views, which retain their textures.
    GpuAsset { meshes, materials }
  }

  fn upload_texture(
    &self,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    encoder: &mut wgpu::CommandEncoder,
    source: &AssetTexture,
    srgb: bool,
  ) -> wgpu::TextureView {
    let format = if srgb {
      wgpu::TextureFormat::Rgba8UnormSrgb
    } else {
      wgpu::TextureFormat::Rgba8Unorm
    };
    let texture = rgba_texture(device, source.width, source.height, format);
    write_rgba(queue, &texture, source.width, source.height, &source.rgba);
    self.mips.encode(device, encoder, &texture, srgb);
    texture.create_view(&Default::default())
  }

  fn upload_material(
    &self,
    device: &wgpu::Device,
    material: &AssetMaterial,
    textures: &HashMap<TextureKey, wgpu::TextureView>,
  ) -> wgpu::BindGroup {
    let map_view = |maybe_index: Option<usize>, srgb| {
      maybe_index.and_then(|index| textures.get(&TextureKey { index, srgb })).unwrap_or(&self.white)
    };
    let uniform = MaterialUniform {
      base_color: material.base_color,
      surface: [material.metallic, material.roughness, material.normal_scale, material.alpha_cutoff.unwrap_or(-1.0)],
      flags: [
        f32::from(u8::from(material.double_sided)),
        f32::from(u8::from(material.maybe_normal.is_some())),
        0.0,
        0.0,
      ],
    };
    let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
      label: Some("Stage glTF material parameters"),
      contents: bytemuck::bytes_of(&uniform),
      usage: wgpu::BufferUsages::UNIFORM,
    });
    let map_entry =
      |binding, view| wgpu::BindGroupEntry { binding, resource: wgpu::BindingResource::TextureView(view) };
    device.create_bind_group(&wgpu::BindGroupDescriptor {
      label: Some("Stage glTF material"),
      layout: &self.material_layout,
      entries: &[
        wgpu::BindGroupEntry { binding: 0, resource: buffer.as_entire_binding() },
        wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.material_sampler) },
        map_entry(2, map_view(material.maybe_base_color, true)),
        map_entry(3, map_view(material.maybe_metallic_roughness, false)),
        map_entry(4, map_view(material.maybe_normal, false)),
      ],
    })
  }
}

impl UploadPlan {
  pub(super) fn new(asset: &DecodedAsset, limits: &wgpu::Limits) -> Result<Self, String> {
    let mut bytes = 0u64;
    let mut materials = BTreeSet::new();
    if asset.meshes.is_empty() {
      return Err("No supported mesh was available to upload.".into());
    }
    for mesh in &asset.meshes {
      let vertex_bytes = (mesh.vertices.len() as u64).saturating_mul(size_of::<Vertex>() as u64);
      let index_bytes = (mesh.indices.len() as u64).saturating_mul(size_of::<u32>() as u64);
      if vertex_bytes == 0
        || index_bytes == 0
        || !mesh.indices.len().is_multiple_of(3)
        || vertex_bytes.max(index_bytes) > limits.max_buffer_size
        || u32::try_from(mesh.indices.len()).is_err()
      {
        return Err("A model mesh is empty or exceeds graphics buffer limits.".into());
      }
      bytes = bytes.saturating_add(vertex_bytes).saturating_add(index_bytes);
      materials.insert(mesh.material);
    }
    let mut textures = BTreeSet::new();
    for &index in &materials {
      let material = asset.materials.get(index).ok_or("A model mesh references a missing material.")?;
      bytes = bytes.saturating_add(size_of::<MaterialUniform>() as u64);
      for (index, srgb) in [
        (material.maybe_base_color, true),
        (material.maybe_metallic_roughness, false),
        (material.maybe_normal, false),
      ] {
        if let Some(index) = index {
          textures.insert(TextureKey { index, srgb });
        }
      }
    }
    for key in &textures {
      let image = asset.textures.get(key.index).ok_or("A model material references a missing texture.")?;
      let (width, height) = (image.width, image.height);
      if width == 0 || height == 0 || width.max(height) > limits.max_texture_dimension_2d {
        return Err("A model texture exceeds this graphics device's size limit.".into());
      }
      let rgba_bytes = u64::from(width) * u64::from(height) * 4;
      if rgba_bytes != image.rgba.len() as u64 {
        return Err("A model texture has incomplete pixel data.".into());
      }
      bytes = bytes.saturating_add(mip_bytes(width, height));
    }
    Ok(Self { bytes, materials, textures })
  }
}

impl GpuAsset {
  pub(super) fn draw(&self, pass: &mut wgpu::RenderPass<'_>, instances: Range<u32>) {
    for mesh in &self.meshes {
      if let Some(material) = self.materials.get(&mesh.material) {
        pass.set_bind_group(1, material, &[]);
        pass.set_vertex_buffer(0, mesh.vertex.slice(..));
        pass.set_index_buffer(mesh.index.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(0..mesh.index_count, 0, instances.clone());
      }
    }
  }
}

impl GpuMesh {
  fn new(device: &wgpu::Device, mesh: &AssetMesh) -> Self {
    let vertices: Vec<_> = mesh
      .vertices
      .iter()
      .map(|v: &AssetVertex| Vertex { position: v.position, normal: v.normal, uv: v.uv, tangent: v.tangent })
      .collect();
    let vertex = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
      label: Some("Stage glTF vertices"),
      contents: bytemuck::cast_slice(&vertices),
      usage: wgpu::BufferUsages::VERTEX,
    });
    let index = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
      label: Some("Stage glTF indices"),
      contents: bytemuck::cast_slice(&mesh.indices),
      usage: wgpu::BufferUsages::INDEX,
    });
    Self { vertex, index, index_count: mesh.indices.len() as u32, material: mesh.material }
  }
}

impl MipPipelines {
  fn new(device: &wgpu::Device) -> Self {
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
      label: Some("Stage glTF mip layout"),
      entries: &[
        fragment_entry(0, texture_binding()),
        fragment_entry(1, wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering)),
      ],
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
      label: Some("Stage glTF mip pipeline layout"),
      bind_group_layouts: &[Some(&layout)],
      immediate_size: 0,
    });
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
      label: Some("Stage glTF mip shader"),
      source: wgpu::ShaderSource::Wgsl(include_str!("../mip.wgsl").into()),
    });
    let make = |format| {
      pipeline(
        device,
        &shader,
        PipelineSpec {
          label: "Stage glTF mipmap",
          vertex: "mip_vertex",
          fragment: "mip_fragment",
          layout: Some(&pipeline_layout),
          buffers: &[],
          format,
          blend: None,
          depth: None,
          samples: 1,
        },
      )
    };
    let linear = make(wgpu::TextureFormat::Rgba8Unorm);
    let srgb = make(wgpu::TextureFormat::Rgba8UnormSrgb);
    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
      label: Some("Stage glTF mip sampler"),
      min_filter: wgpu::FilterMode::Linear,
      mag_filter: wgpu::FilterMode::Linear,
      ..Default::default()
    });
    Self { layout, sampler, linear, srgb }
  }

  fn encode(&self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder, texture: &wgpu::Texture, srgb: bool) {
    let pipeline = if srgb { &self.srgb } else { &self.linear };
    let level_view = |level| {
      texture.create_view(&wgpu::TextureViewDescriptor {
        base_mip_level: level,
        mip_level_count: Some(1),
        ..Default::default()
      })
    };
    let mut source = level_view(0);
    for level in 1..texture.mip_level_count() {
      let target = level_view(level);
      let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("Stage glTF mip source"),
        layout: &self.layout,
        entries: &[
          wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&source) },
          wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler) },
        ],
      });
      let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("Stage texture downsample"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
          view: &target,
          depth_slice: None,
          resolve_target: None,
          ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
        })],
        ..Default::default()
      });
      pass.set_pipeline(pipeline);
      pass.set_bind_group(0, &group, &[]);
      pass.draw(0..3, 0..1);
      drop(pass);
      source = target;
    }
  }
}

fn rgba_texture(device: &wgpu::Device, width: u32, height: u32, format: wgpu::TextureFormat) -> wgpu::Texture {
  device.create_texture(&wgpu::TextureDescriptor {
    label: Some("Stage glTF texture"),
    size: extent(width, height),
    mip_level_count: mip_levels(width, height),
    sample_count: 1,
    dimension: wgpu::TextureDimension::D2,
    format,
    usage: wgpu::TextureUsages::TEXTURE_BINDING
      | wgpu::TextureUsages::COPY_DST
      | wgpu::TextureUsages::RENDER_ATTACHMENT,
    view_formats: &[],
  })
}

fn write_rgba(queue: &wgpu::Queue, texture: &wgpu::Texture, width: u32, height: u32, rgba: &[u8]) {
  queue.write_texture(
    texture.as_image_copy(),
    rgba,
    wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(width * 4), rows_per_image: Some(height) },
    extent(width, height),
  );
}

fn extent(width: u32, height: u32) -> wgpu::Extent3d {
  wgpu::Extent3d { width, height, depth_or_array_layers: 1 }
}

fn mip_levels(width: u32, height: u32) -> u32 {
  u32::BITS - width.max(height).leading_zeros()
}

fn mip_bytes(width: u32, height: u32) -> u64 {
  (0..mip_levels(width, height))
    .map(|level| u64::from((width >> level).max(1)) * u64::from((height >> level).max(1)) * 4)
    .sum()
}

fn texture_binding() -> wgpu::BindingType {
  wgpu::BindingType::Texture {
    sample_type: wgpu::TextureSampleType::Float { filterable: true },
    view_dimension: wgpu::TextureViewDimension::D2,
    multisampled: false,
  }
}

fn fragment_entry(binding: u32, ty: wgpu::BindingType) -> wgpu::BindGroupLayoutEntry {
  wgpu::BindGroupLayoutEntry { binding, ty, visibility: wgpu::ShaderStages::FRAGMENT, count: None }
}
