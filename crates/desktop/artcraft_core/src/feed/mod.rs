//! The generation feed's data: running, failed and finished jobs and the library pages.

pub mod store;
pub mod types;

/// Looks up a model's display name and maker for the cards' model chip.
pub trait ModelNames {
  fn display_name(&self, model_id: &str) -> String;
  fn creator(&self, model_id: &str) -> String;
}
