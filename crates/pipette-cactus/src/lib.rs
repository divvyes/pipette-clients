//! Cactus (cactus-compute/engine) as a Pipette measurement target: the
//! `end_to_end_latency` benchmark, run in process through the engine's C API.
//!
//! Not a full runtime: no plan-types runtime kind, no artifact install, no
//! `pipette` CLI dispatch. See the crate README for what remains.

pub mod engine;
pub mod measure;

/// The engine is linked on Android only (see `build.rs`); elsewhere the crate
/// builds for its host tests.
#[cfg(target_os = "android")]
pub mod ffi;

/// The engine version the binary was linked against, from `CACTUS_VERSION`.
pub const CACTUS_VERSION: &str = env!("CACTUS_VERSION");
