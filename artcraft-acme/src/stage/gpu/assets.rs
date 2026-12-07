mod resources;

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;
use std::time::Instant;

use artcraft_stage::asset::DecodedAsset;
use bytemuck::{Pod, Zeroable};

use self::resources::{AssetResources, GpuAsset, UploadPlan};
use super::mesh::normal_transform;
use super::{AssetRenderIssue, INITIAL_UPLOAD_BYTES, RenderAsset, VertexUpload, linear_color};

const GPU_BUDGET_BYTES: u64 = 192 * 1024 * 1024;
const GPU_MAX_ASSETS: usize = 128;
const MAX_VISIBLE_TRIANGLES: usize = 1_000_000;
const MAX_FRAME_ISSUES: usize = 32;
const GPU_CAPACITY_MESSAGE: &str = "The viewport GPU asset cache is full. Hide other models to free space.";

pub(super) struct AssetRenderer {
  resources: AssetResources,
  cache: HashMap<u64, CachedAsset>,
  resident_bytes: u64,
  frame: u64,
  instances: Vec<AssetInstance>,
  vertex_buffer: VertexUpload,
}

#[derive(Default)]
pub(super) struct AssetFrame {
  batches: Vec<AssetBatch>,
  pub(super) issues: Vec<AssetRenderIssue>,
  pub(super) issue_count: usize,
}

struct CachedAsset {
  gpu: GpuAsset,
  bytes: u64,
  last_used: u64,
}

struct AssetBatch {
  key: u64,
  all: Range<u32>,
  selected: Range<u32>,
}

struct PendingAsset<'a> {
  key: u64,
  source: &'a DecodedAsset,
  plan: UploadPlan,
}

#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
struct AssetInstance {
  world: [[f32; 4]; 4],
  normal: [[f32; 3]; 3],
  color: [f32; 4],
  options: [f32; 3],
}

impl AssetRenderer {
  pub(super) fn new(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    scene: &wgpu::BindGroupLayout,
    samples: u32,
  ) -> Result<Self, String> {
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let resources = AssetResources::new(device, queue, scene, samples);
    let vertex_buffer = VertexUpload::new(device, "Stage glTF instance upload", INITIAL_UPLOAD_BYTES);
    if let Some(error) = pollster::block_on(scope.pop()) {
      return Err(format!("Stage could not initialize model rendering. {error}"));
    }
    Ok(Self {
      resources,
      cache: HashMap::new(),
      resident_bytes: 0,
      frame: 0,
      instances: Vec::new(),
      vertex_buffer,
    })
  }

  pub(super) fn prepare(
    &mut self,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    assets: &[RenderAsset],
  ) -> Result<AssetFrame, String> {
    if assets.is_empty() {
      return Ok(AssetFrame::default());
    }
    u32::try_from(assets.len()).map_err(|_| "Too many Stage model instances to render.")?;
    self.frame = self.frame.saturating_add(1);
    self.instances.clear();
    self
      .instances
      .try_reserve(assets.len())
      .map_err(|_| "Stage could not allocate its model instances.")?;

    let mut frame = AssetFrame::default();
    let mut active = HashSet::new();
    let mut active_bytes = 0;
    let mut active_triangles = 0;
    let mut uploads = Vec::new();
    let limits = device.limits();
    for group in group_assets(assets) {
      let Some(&model) = group.first() else {
        continue;
      };
      let key = model.key;
      let triangles = model.asset.triangle_count.saturating_mul(group.len());
      if triangles > MAX_VISIBLE_TRIANGLES - active_triangles {
        frame.issue(
          key,
          "The viewport triangle budget is full. Hide other model instances to free space.".into(),
        );
        continue;
      }
      if group.iter().any(|item| {
        !Arc::ptr_eq(&model.asset, &item.asset) || !item.matrix.iter().flatten().all(|value| value.is_finite())
      }) {
        frame.issue(key, "This model has an invalid viewport transform or asset key.".into());
        continue;
      }
      let (bytes, maybe_upload) = if let Some(cached) = self.cache.get(&key) {
        (cached.bytes, None)
      } else {
        match UploadPlan::new(&model.asset, &limits) {
          Ok(plan) => (
            plan.bytes,
            Some(PendingAsset {
              key,
              source: &model.asset,
              plan,
            }),
          ),
          Err(error) => {
            frame.issue(key, error);
            continue;
          },
        }
      };
      if bytes > GPU_BUDGET_BYTES {
        frame.issue(key, "This model exceeds the viewport GPU asset budget.".into());
        continue;
      }
      if active.len() >= GPU_MAX_ASSETS || bytes > GPU_BUDGET_BYTES - active_bytes {
        frame.issue(key, GPU_CAPACITY_MESSAGE.into());
        continue;
      }
      frame.batches.push(self.append_group(key, &group));
      active.insert(key);
      active_bytes += bytes;
      active_triangles += triangles;
      if let Some(upload) = maybe_upload {
        uploads.push(upload);
      } else if let Some(cached) = self.cache.get_mut(&key) {
        cached.last_used = self.frame;
      }
    }
    self
      .vertex_buffer
      .write(device, queue, bytemuck::cast_slice(&self.instances))?;
    if !uploads.is_empty() {
      self.upload_pending(device, queue, uploads, &active, &mut frame);
    }
    Ok(frame)
  }

  pub(super) fn draw(&self, pass: &mut wgpu::RenderPass<'_>, frame: &AssetFrame, selection: bool) {
    if frame.batches.is_empty() || (selection && !frame.has_selection()) {
      return;
    }
    pass.set_pipeline(if selection {
      &self.resources.selection
    } else {
      &self.resources.lit
    });
    pass.set_vertex_buffer(1, self.vertex_buffer.buffer.slice(..));
    for batch in &frame.batches {
      let range = if selection { &batch.selected } else { &batch.all };
      if !range.is_empty()
        && let Some(asset) = self.cache.get(&batch.key)
      {
        asset.gpu.draw(pass, range.clone());
      }
    }
  }

  fn append_group(&mut self, key: u64, assets: &[&RenderAsset]) -> AssetBatch {
    let first = self.instances.len() as u32;
    self.instances.extend(
      assets
        .iter()
        .copied()
        .filter(|asset| asset.selected)
        .map(AssetInstance::new),
    );
    let selection_end = self.instances.len() as u32;
    self.instances.extend(
      assets
        .iter()
        .copied()
        .filter(|asset| !asset.selected)
        .map(AssetInstance::new),
    );
    AssetBatch {
      key,
      all: first..self.instances.len() as u32,
      selected: first..selection_end,
    }
  }

  fn upload_pending(
    &mut self,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    assets: Vec<PendingAsset<'_>>,
    active: &HashSet<u64>,
    frame: &mut AssetFrame,
  ) {
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
      label: Some("Stage glTF uploads"),
    });
    for asset in assets {
      let bytes = asset.plan.bytes;
      let Some(evictions) = self.make_room(bytes, active) else {
        frame.issue(asset.key, GPU_CAPACITY_MESSAGE.into());
        continue;
      };
      let start = Instant::now();
      let gpu = self
        .resources
        .upload(device, queue, &mut encoder, asset.source, &asset.plan);
      self.cache.insert(
        asset.key,
        CachedAsset {
          gpu,
          bytes,
          last_used: self.frame,
        },
      );
      self.resident_bytes += bytes;
      log::info!(
        "Stage GPU asset {} staged {} triangles and {:.2} MiB in {:.1} ms. Cache {:.2} MiB across {} assets ({} evicted).",
        asset.key,
        asset.source.triangle_count,
        mib(bytes),
        start.elapsed().as_secs_f64() * 1000.0,
        mib(self.resident_bytes),
        self.cache.len(),
        evictions,
      );
    }
    // Commit mip generation with the uploads before entering the fallible frame readback.
    queue.submit([encoder.finish()]);
  }

  fn make_room(&mut self, bytes: u64, active: &HashSet<u64>) -> Option<usize> {
    let mut evicted = 0;
    while self.cache.len() >= GPU_MAX_ASSETS || bytes > GPU_BUDGET_BYTES - self.resident_bytes {
      let (&key, _) = self
        .cache
        .iter()
        .filter(|(key, _)| !active.contains(key))
        .min_by_key(|(key, value)| (value.last_used, **key))?;
      let removed = self.cache.remove(&key)?;
      self.resident_bytes -= removed.bytes;
      evicted += 1;
    }
    Some(evicted)
  }
}

impl AssetFrame {
  pub(super) fn has_selection(&self) -> bool {
    self.batches.iter().any(|batch| !batch.selected.is_empty())
  }

  fn issue(&mut self, key: u64, message: String) {
    self.issue_count += 1;
    if self.issues.len() < MAX_FRAME_ISSUES {
      self.issues.push(AssetRenderIssue { key, message });
    }
  }
}

impl AssetInstance {
  fn new(asset: &RenderAsset) -> Self {
    let (normal, handedness) = normal_transform(&asset.matrix);
    let metallic = asset
      .maybe_metallic
      .filter(|metallic| metallic.is_finite())
      .map(|metallic| metallic.clamp(0.0, 1.0))
      .unwrap_or(-1.0);
    Self {
      world: asset.matrix,
      normal,
      color: asset.maybe_color.map_or([1.0; 4], linear_color),
      options: [metallic, f32::from(u8::from(asset.maybe_color.is_some())), handedness],
    }
  }
}

fn group_assets(assets: &[RenderAsset]) -> Vec<Vec<&RenderAsset>> {
  let mut groups = Vec::<Vec<_>>::new();
  let mut groups_by_key = HashMap::new();
  for asset in assets {
    let index = *groups_by_key.entry(asset.key).or_insert_with(|| {
      let index = groups.len();
      groups.push(Vec::new());
      index
    });
    if let Some(group) = groups.get_mut(index) {
      group.push(asset);
    }
  }
  // Keep the selected model visible under pressure, then prefer scene order.
  groups.sort_by_key(|group| !group.iter().any(|asset| asset.selected));
  groups
}

fn mib(bytes: u64) -> f64 {
  bytes as f64 / 1_048_576.0
}
