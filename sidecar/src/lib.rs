//! Pure, core-independent sidecar modules.
//!
//! These modules only need `serde`/`serde_json` so their unit tests can run on Linux CI without
//! compiling the Windows-only `clipforge-core` recording engine (which the binary links on
//! Windows). Request/prep/assets/main stay in the binary target.

pub mod camera;
pub mod planner;
pub mod preset;
pub mod protocol;
