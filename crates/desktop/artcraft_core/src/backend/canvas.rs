//! Canvas image edits and mask-based fills on ArtCraft.

use std::io::Cursor;

use artcraft_api_defs::generate::image::inpaint::flux_pro_1_inpaint_image::{
  FluxPro1InpaintImageNumImages, FluxPro1InpaintImageRequest,
};
use artcraft_api_defs::omni_gen::cost_and_generate_requests::omni_gen_image_cost_and_generate_request::OmniGenImageCostAndGenerateRequest;
use artcraft_client::credentials::storyteller_credential_set::StorytellerCredentialSet;
use artcraft_client::endpoints::generate::image::inpaint::flux_pro_1_inpaint_image::flux_pro_1_inpaint_image;
use artcraft_client::endpoints::media_files::upload_image_media_file_from_bytes::{
  ImageType, UploadImageBytesArgs, upload_image_media_file_from_bytes,
};
use artcraft_client::endpoints::omni_gen::generate::image::omni_gen_image::omni_gen_image_generate;
use artcraft_client::error::storyteller_error::StorytellerError;
use enums::common::generation::common_image_model::CommonImageModel;
use image::codecs::png::PngEncoder;
use image::{ExtendedColorType, ImageEncoder, ImageFormat, ImageReader, Limits};
use tokens::tokens::generic_inference_jobs::InferenceJobToken;
use tokens::tokens::media_files::MediaFileToken;

use super::tools::{ToolEvent, ToolSubmission};
use super::{Api, Backend, api_message, api_status};

pub struct CanvasRequest {
  pub image_png: Vec<u8>,
  pub prompt: String,
  pub kind: CanvasKind,
}

pub enum CanvasKind {
  Prompted,
  /// Pixels with nonzero alpha identify the areas to fill.
  Inpaint {
    mask_png: Vec<u8>,
  },
}

struct PreparedCanvas {
  image_png: Vec<u8>,
  prompt: String,
  maybe_mask: Option<Vec<u8>>,
}

impl Backend {
  /// Uploads the canvas and any painted mask as intermediate files, then submits one job.
  pub fn submit_canvas(&self, id: u64, request: CanvasRequest) {
    let api = self.api();
    let tools = self.tools_tx.clone();
    let ctx = self.ctx.clone();
    self.spawn(move |tx| async move {
      let result = submit(&api, request).await.map(|job| ToolSubmission::Session(vec![job]));
      let refresh_credits = result.is_ok();
      let _ = tools.send(ToolEvent::Submitted { id, result });
      ctx.request_repaint();
      if refresh_credits {
        api.send_credits(&tx).await;
      }
    });
  }
}

async fn submit(api: &Api, request: CanvasRequest) -> Result<String, String> {
  let creds = api.creds.as_ref().ok_or("Sign in to ArtCraft before editing the canvas.")?;
  let PreparedCanvas { image_png, prompt, maybe_mask } = tokio::task::spawn_blocking(move || prepare(request))
    .await
    .map_err(|_| "Couldn't prepare the canvas for upload.".to_owned())??;
  let image = upload_png(api, creds, image_png, "canvas image").await?;
  if let Some(mask_png) = maybe_mask {
    let mask = upload_png(api, creds, mask_png, "painted mask").await?;
    let reply = flux_pro_1_inpaint_image(&api.host, Some(creds), inpaint_request(image, mask, prompt))
      .await
      .map_err(|error| request_error(&error, "Mask Inpaint"))?;
    accepted(reply.success, reply.inference_job_token)
  } else {
    let reply = omni_gen_image_generate(&api.host, Some(creds), edit_request(image, prompt))
      .await
      .map_err(|error| request_error(&error, "Prompted Edit"))?;
    accepted(reply.success, reply.inference_job_token)
  }
}

fn prepare(request: CanvasRequest) -> Result<PreparedCanvas, String> {
  let CanvasRequest { image_png, prompt, kind } = request;
  let prompt = prompt.trim().to_owned();
  let size = png_reader(&image_png).into_dimensions().map_err(|_| "The canvas image isn't a valid PNG.")?;
  let maybe_mask = match kind {
    CanvasKind::Prompted if prompt.is_empty() => return Err("Enter a prompt to edit the canvas.".into()),
    CanvasKind::Prompted => None,
    CanvasKind::Inpaint { mask_png } => Some(painted_mask(&mask_png, size)?),
  };
  Ok(PreparedCanvas { image_png, prompt, maybe_mask })
}

fn painted_mask(mask_png: &[u8], size: (u32, u32)) -> Result<Vec<u8>, String> {
  let dimensions = png_reader(mask_png).into_dimensions().map_err(|_| "The painted mask isn't a valid PNG.")?;
  if dimensions != size {
    return Err("The painted mask must match the canvas dimensions.".into());
  }

  let mut decoder = png_reader(mask_png);
  let mut limits = Limits::default();
  limits.max_image_width = Some(size.0);
  limits.max_image_height = Some(size.1);
  decoder.limits(limits);
  let mut mask = decoder.decode().map_err(|_| "The painted mask couldn't be decoded.")?.into_rgba8();
  let mut painted = false;
  for pixel in mask.pixels_mut() {
    // Flux wants opaque black for preserved pixels and opaque white for every nonzero alpha.
    let fill = if pixel[3] == 0 { 0 } else { 255 };
    pixel.0 = [fill, fill, fill, 255];
    painted |= fill != 0;
  }
  if !painted {
    return Err("Paint an area of the canvas before using Mask Inpaint.".into());
  }
  let mut png = Vec::new();
  PngEncoder::new(&mut png)
    .write_image(mask.as_raw(), size.0, size.1, ExtendedColorType::Rgba8)
    .map_err(|_| "Couldn't prepare the painted mask for ArtCraft.")?;
  Ok(png)
}

fn png_reader(bytes: &[u8]) -> ImageReader<Cursor<&[u8]>> {
  ImageReader::with_format(Cursor::new(bytes), ImageFormat::Png)
}

async fn upload_png(
  api: &Api,
  creds: &StorytellerCredentialSet,
  png: Vec<u8>,
  label: &str,
) -> Result<MediaFileToken, String> {
  let reply = upload_image_media_file_from_bytes(UploadImageBytesArgs {
    api_host: &api.host,
    maybe_creds: Some(creds),
    image_bytes: png,
    image_type: ImageType::Png,
    is_intermediate_system_file: true,
    maybe_generation_provider: None,
  })
  .await
  .map_err(|error| format!("Couldn't upload the {label}. {}", api_message(&error)))?;
  if !reply.success || reply.media_file_token.as_str().trim().is_empty() {
    return Err(format!("ArtCraft did not accept the {label} upload."));
  }
  Ok(reply.media_file_token)
}

fn edit_request(image: MediaFileToken, prompt: String) -> OmniGenImageCostAndGenerateRequest {
  OmniGenImageCostAndGenerateRequest {
    idempotency_token: Some(uuid::Uuid::new_v4().to_string()),
    model: Some(CommonImageModel::NanoBanana),
    prompt: Some(prompt),
    image_media_tokens: Some(vec![image]),
    resolution: None,
    aspect_ratio: None,
    quality: None,
    image_batch_count: Some(1),
    adjust_horizontal_angle: None,
    adjust_vertical_angle: None,
    adjust_zoom: None,
  }
}

fn inpaint_request(image: MediaFileToken, mask: MediaFileToken, prompt: String) -> FluxPro1InpaintImageRequest {
  FluxPro1InpaintImageRequest {
    uuid_idempotency_token: uuid::Uuid::new_v4().to_string(),
    prompt: Some(prompt),
    image_media_token: image,
    mask_media_token: mask,
    num_images: Some(FluxPro1InpaintImageNumImages::One),
  }
}

fn accepted(success: bool, token: InferenceJobToken) -> Result<String, String> {
  if success && !token.as_str().trim().is_empty() {
    Ok(token.to_string())
  } else {
    Err("ArtCraft returned no canvas edit job.".into())
  }
}

fn request_error(error: &StorytellerError, label: &str) -> String {
  match api_status(error) {
    Some(404 | 501) => format!("{label} is unavailable on this ArtCraft server."),
    _ => api_message(error),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  use image::{DynamicImage, RgbaImage};
  use serde_json::json;

  #[test]
  fn mask_alpha_maps_to_fill_or_preserve_pixels() {
    let mask = png(2, &[[160, 160, 160, 0], [8, 12, 16, 1]]);
    let prepared = prepare(CanvasRequest {
      image_png: png(2, &[[10, 30, 100, 255], [40, 30, 0, 255]]),
      prompt: "Repair".into(),
      kind: CanvasKind::Inpaint { mask_png: mask },
    })
    .unwrap();
    let normalized = png_reader(&prepared.maybe_mask.unwrap()).decode().unwrap().into_rgba8();
    assert_eq!(normalized.dimensions(), (2, 1));
    assert_eq!(normalized.into_raw(), [0, 0, 0, 255, 255, 255, 255, 255]);
  }

  #[test]
  fn mismatched_or_unpainted_masks_are_rejected_before_upload() {
    let image_png = png(2, &[[0, 0, 0, 255]; 2]);
    let same_size_but_empty = png(2, &[[255, 255, 255, 0]; 2]);
    let different_size = png(1, &[[255, 255, 255, 255]]);
    for (mask_png, expected) in [(same_size_but_empty, "Paint an area"), (different_size, "canvas dimensions")] {
      let request = CanvasRequest {
        image_png: image_png.clone(),
        prompt: "Repair".into(),
        kind: CanvasKind::Inpaint { mask_png },
      };
      assert!(prepare(request).is_err_and(|error| error.contains(expected)));
    }
  }

  #[test]
  fn edit_and_inpaint_send_their_source_tokens_in_the_expected_fields() {
    let image = MediaFileToken::new_from_str("canvas_image");
    let mask = MediaFileToken::new_from_str("painted_mask");
    let edit = serde_json::to_value(edit_request(image.clone(), "Recolor".into())).unwrap();
    assert_eq!(edit["model"], "nano_banana");
    assert_eq!(edit["image_media_tokens"], json!(["canvas_image"]));
    assert_eq!(edit["image_batch_count"], 1);
    let inpaint = serde_json::to_value(inpaint_request(image, mask, "Repair".into())).unwrap();
    assert_eq!(inpaint["image_media_token"], "canvas_image");
    assert_eq!(inpaint["mask_media_token"], "painted_mask");
    assert_eq!(inpaint["num_images"], "one");
  }

  fn png(width: u32, pixels: &[[u8; 4]]) -> Vec<u8> {
    let image = RgbaImage::from_raw(width, 1, pixels.iter().flatten().copied().collect()).unwrap();
    let mut out = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(image).write_to(&mut out, ImageFormat::Png).unwrap();
    out.into_inner()
  }
}
