//! ArtCraft's desktop core, free of any GUI toolkit: the API backend (sessions, generation, jobs,
//! uploads, providers), the model catalog, the feed store, prompt references, audio playback and
//! the media cache. The egui app (`artcraft-native`) and the AcmeUI app (`artcraft-acme`) are
//! both views over this crate.
//!
//! The UI tells the core how to wake it with a [`repaint::Repaint`] handle; results come back as
//! [`backend::Event`]s that the UI drains once per frame.

pub mod backend;
pub mod feed;
pub mod models;
pub mod refs;
pub mod repaint;
