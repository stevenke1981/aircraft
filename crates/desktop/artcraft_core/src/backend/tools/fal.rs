//! Direct background removal billed to the user's connected fal account.

use fal_client::creds::fal_api_key::FalApiKey;
use fal_client::error::fal_error::FalError;
use fal_client::error::fal_error_plus::FalErrorPlus;
use fal_client::requests::api::image::background::rembg_remove_background::api::RembgRemoveBackgroundRequest;
use fal_client::requests::core_api::queue_response::QueueResponse;
use fal_client::requests::traits::fal_endpoint_trait::FalEndpoint;
use tokens::tokens::batch_generations::BatchGenerationToken;
use url::Url;

use crate::backend::providers::accounts::ProviderAccounts;
use crate::backend::providers::jobs::ProviderJob;
use crate::backend::providers::Provider;

pub(super) async fn submit_background(accounts: &ProviderAccounts, image_url: &str) -> Result<ProviderJob, String> {
  let key = accounts.fal_key().ok_or("Connect a fal API key to remove backgrounds with fal.")?;
  if !Url::parse(image_url).is_ok_and(|url| matches!(url.scheme(), "http" | "https") && url.has_host()) {
    return Err("The source image needs a valid CDN link before sending it to fal.".to_owned());
  }
  let api_key = FalApiKey::from_str(&key);
  let request = RembgRemoveBackgroundRequest { image_url: image_url.to_owned() };
  let response = request.send_queue_request(&api_key).await.map_err(submit_error)?;
  job_from_queue(response)
}

fn job_from_queue(queue: QueueResponse) -> Result<ProviderJob, String> {
  if queue.request_id.trim().is_empty()
    || ![&queue.status_url, &queue.response_url].into_iter().all(|link| {
      Url::parse(link).is_ok_and(|url| url.scheme() == "https" && url.host_str() == Some("queue.fal.run"))
    })
  {
    return Err("fal returned incomplete tracking information. Check the job on fal before retrying.".to_owned());
  }
  Ok(ProviderJob {
    id: format!("local_{}", uuid::Uuid::new_v4()),
    provider: Provider::Fal,
    model_id: "rembg".to_owned(),
    prompt: String::new(),
    created_at: chrono::Utc::now().timestamp(),
    batch_count: 1,
    provider_job_id: queue.request_id,
    maybe_status_url: Some(queue.status_url),
    maybe_response_url: Some(queue.response_url),
    maybe_prompt_token: None,
    batch_token: BatchGenerationToken::generate().to_string(),
    upload_tokens: Vec::new(),
    uploaded: Vec::new(),
  })
}

fn submit_error(error: FalErrorPlus) -> String {
  match error {
    FalErrorPlus::FalBillingError(_) => "Please set up billing on fal's website to use it with ArtCraft.",
    FalErrorPlus::FalApiKeyError(_) => "fal rejected the connected API key. Replace it and try again.",
    FalErrorPlus::FalError(FalError::RequestError(error)) | FalErrorPlus::ReqwestError(error)
      if error.is_connect() =>
    {
      "Couldn't connect to fal. Check your connection and try again."
    },
    FalErrorPlus::FalError(FalError::RequestError(error)) | FalErrorPlus::ReqwestError(error)
      if error.is_timeout() =>
    {
      "fal did not confirm submission. Check your fal queue before retrying."
    },
    _ => "fal could not confirm background removal. Check your fal queue before retrying.",
  }
  .to_owned()
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn accepted_requests_keep_the_queue_identity_for_the_provider_worker() {
    let job = job_from_queue(accepted_queue()).unwrap();
    let response = accepted_queue();
    assert_eq!(job.provider, Provider::Fal);
    assert_eq!(job.provider_job_id, response.request_id);
    assert_eq!(job.maybe_status_url.as_deref(), Some(response.status_url.as_str()));
    assert_eq!(job.maybe_response_url.as_deref(), Some(response.response_url.as_str()));
    assert!(job.upload_tokens.is_empty() && job.uploaded.is_empty());
  }

  #[test]
  fn the_worker_receives_only_usable_queue_links_and_errors_omit_fal_response_bodies() {
    let mut queue = accepted_queue();
    queue.response_url = "http://queue.fal.run/fal-ai/imageutils/rembg/requests/example".to_owned();
    assert!(job_from_queue(queue).is_err());
    let message = submit_error(FalErrorPlus::FalApiKeyError("private response contents".to_owned()));
    assert!(message.contains("API key") && !message.contains("private response contents"));
  }

  fn accepted_queue() -> QueueResponse {
    QueueResponse {
      request_id: "example".to_owned(),
      status_url: "https://queue.fal.run/fal-ai/imageutils/rembg/requests/example/status".to_owned(),
      response_url: "https://queue.fal.run/fal-ai/imageutils/rembg/requests/example".to_owned(),
      cancel_url: "https://queue.fal.run/fal-ai/imageutils/rembg/requests/example/cancel".to_owned(),
    }
  }
}
