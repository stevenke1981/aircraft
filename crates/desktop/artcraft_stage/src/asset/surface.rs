use std::io::Cursor;

use gltf::image::Source;
use gltf::material::AlphaMode;
use gltf::texture::{MagFilter, MinFilter, WrappingMode};
use gltf::{Material, Texture};
use image::{DynamicImage, ImageDecoder, ImageError, ImageFormat, ImageReader, Limits};

use super::{AssetError, AssetMaterial, AssetTexture, MAX_TEXTURE_BYTES, MAX_TEXTURE_EDGE, invalid, limit, unsupported};

pub(super) struct Surface<'a> {
  pub materials: Vec<AssetMaterial>,
  pub textures: Vec<AssetTexture>,
  data: &'a [u8],
  material_indices: Vec<Option<usize>>,
  image_indices: Vec<Option<usize>>,
  decoded_texture_bytes: usize,
}

impl<'a> Surface<'a> {
  pub fn new(data: &'a [u8], image_count: usize, material_count: usize) -> Self {
    Self {
      materials: Vec::new(),
      textures: Vec::new(),
      data,
      material_indices: vec![None; material_count + 1],
      image_indices: vec![None; image_count],
      decoded_texture_bytes: 0,
    }
  }

  pub fn material(&mut self, source: Material<'_>, uv: bool) -> Result<usize, AssetError> {
    let slot = source.index().map_or(0, |index| index + 1);
    let pbr = source.pbr_metallic_roughness();
    let base_texture = pbr.base_color_texture();
    let metal_texture = pbr.metallic_roughness_texture();
    let normal_texture = source.normal_texture();
    if !uv && (base_texture.is_some() || metal_texture.is_some() || normal_texture.is_some()) {
      return Err(invalid("A textured primitive has no TEXCOORD_0 vertices."));
    }
    if let Some(index) = self.material_indices[slot] {
      return Ok(index);
    }
    let alpha_cutoff = match source.alpha_mode() {
      AlphaMode::Opaque => None,
      AlphaMode::Mask => Some(source.alpha_cutoff().unwrap_or(0.5)),
      AlphaMode::Blend => return Err(unsupported("Alpha blending is not supported. Use OPAQUE or MASK.")),
    };
    if source.occlusion_texture().is_some_and(|texture| texture.strength() != 0.0)
      || source.emissive_factor().into_iter().any(|component| component != 0.0)
    {
      return Err(unsupported("Materials with ambient occlusion or emissive shading are not supported."));
    }
    let base_color = pbr.base_color_factor();
    let metallic = pbr.metallic_factor();
    let roughness = pbr.roughness_factor();
    let normal_scale = normal_texture.as_ref().map_or(1.0, |texture| texture.scale());
    if base_color.into_iter().chain([metallic, roughness]).any(|value| !(0.0..=1.0).contains(&value))
      || !normal_scale.is_finite()
      || alpha_cutoff.is_some_and(|value| !value.is_finite() || value < 0.0)
    {
      return Err(invalid("A PBR material has a non-finite or out-of-range factor."));
    }

    let maybe_base_color =
      base_texture.map(|texture| self.texture(texture.texture(), texture.tex_coord())).transpose()?;
    let maybe_metallic_roughness =
      metal_texture.map(|texture| self.texture(texture.texture(), texture.tex_coord())).transpose()?;
    let maybe_normal =
      normal_texture.map(|texture| self.texture(texture.texture(), texture.tex_coord())).transpose()?;
    let index = self.materials.len();
    self.materials.push(AssetMaterial {
      base_color,
      metallic,
      roughness,
      maybe_base_color,
      maybe_metallic_roughness,
      maybe_normal,
      normal_scale,
      double_sided: source.double_sided(),
      alpha_cutoff,
    });
    self.material_indices[slot] = Some(index);
    Ok(index)
  }

  fn texture(&mut self, texture: Texture<'_>, coordinates: u32) -> Result<usize, AssetError> {
    if coordinates != 0 {
      return Err(unsupported("Only the TEXCOORD_0 texture UV channel is supported."));
    }
    let sampler = texture.sampler();
    if sampler.wrap_s() != WrappingMode::Repeat
      || sampler.wrap_t() != WrappingMode::Repeat
      || sampler.mag_filter().is_some_and(|filter| filter != MagFilter::Linear)
      || sampler.min_filter().is_some_and(|filter| filter != MinFilter::LinearMipmapLinear)
    {
      return Err(unsupported("Only repeating textures with linear filtering and trilinear mipmaps are supported."));
    }
    let image = texture.source();
    if let Some(index) = self.image_indices[image.index()] {
      return Ok(index);
    }
    let Source::View { view, mime_type } = image.source() else {
      return Err(unsupported("Embed the model's texture images into the GLB."));
    };
    let format = match mime_type {
      "image/png" => ImageFormat::Png,
      "image/jpeg" => ImageFormat::Jpeg,
      _ => return Err(unsupported("Embedded textures must be PNG or JPEG.")),
    };
    let bytes = self
      .data
      .get(view.offset()..view.offset() + view.length())
      .ok_or_else(|| invalid("An image leaves the embedded buffer."))?;
    let index = self.textures.len();
    let image_index = image.index();
    let texture = decode_texture(bytes, format, self.decoded_texture_bytes, image_index)?;
    self.decoded_texture_bytes += texture.rgba.len();
    self.textures.push(texture);
    self.image_indices[image_index] = Some(index);
    Ok(index)
  }
}

fn decode_texture(
  bytes: &[u8],
  format: ImageFormat,
  retained: usize,
  index: usize,
) -> Result<AssetTexture, AssetError> {
  let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
  let mut limits = Limits::default();
  limits.max_image_width = Some(MAX_TEXTURE_EDGE);
  limits.max_image_height = Some(MAX_TEXTURE_EDGE);
  limits.max_alloc = Some(2 * MAX_TEXTURE_BYTES as u64);
  reader.limits(limits);
  let decoder = reader.into_decoder().map_err(|error| image_error(error, index))?;
  let (width, height) = decoder.dimensions();
  if width == 0 || height == 0 || decoder.color_type().bytes_per_pixel() != decoder.color_type().channel_count() {
    return Err(unsupported(format!("Texture {index} must use nonempty 8-bit channels.")));
  }
  limit(width.max(height) as usize, MAX_TEXTURE_EDGE as usize, "texture edge pixels")?;
  limit(retained + 4 * width as usize * height as usize, MAX_TEXTURE_BYTES, "decoded texture bytes")?;
  let image = DynamicImage::from_decoder(decoder).map_err(|error| image_error(error, index))?;
  Ok(AssetTexture { width, height, rgba: image.into_rgba8().into_raw() })
}

fn image_error(error: ImageError, index: usize) -> AssetError {
  if let ImageError::Limits(error) = &error {
    if matches!(error.kind(), image::error::LimitErrorKind::DimensionError) {
      return AssetError::TooLarge { resource: "texture edge pixels", limit: MAX_TEXTURE_EDGE as usize };
    }
    return AssetError::TooLarge { resource: "temporary texture decoder bytes", limit: 2 * MAX_TEXTURE_BYTES };
  }
  invalid(format!("Texture {index} could not be decoded. {error}"))
}
