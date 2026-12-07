//! How background work wakes the UI.

use std::sync::Arc;
use std::time::Duration;

/// A shareable handle that asks the UI for another frame.
pub type RepaintHandle = Arc<dyn Repaint>;

/// Implemented by each GUI toolkit's adapter (an egui `Context`, an AcmeUI proxy, ...).
pub trait Repaint: Send + Sync + 'static {
  /// Ask for a new frame as soon as possible.
  fn request_repaint(&self);

  /// Ask for a new frame after `delay`.
  fn request_repaint_after(&self, delay: Duration);
}

/// For headless use and tests: nobody to wake.
pub struct NoRepaint;

impl Repaint for NoRepaint {
  fn request_repaint(&self) {}

  fn request_repaint_after(&self, _delay: Duration) {}
}
