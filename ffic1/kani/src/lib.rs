//! FFIC1: the Rust side of the boundary, and its proofs with Kani (`cargo kani`, see docs/FFIC1.md).
//!
//! - `shim` and `spec` are the same files the combined program compiles (ffic1/rust/).
//! - `obligations` is GENERATED from the Rattle contracts (ffic1/gen/obligations.py): one harness per
//!   import (Rattle calls Rust), one contract stub per export (Rust calls Rattle).
//! - `props` holds what the contracts do not say but the composition uses: that the Rattle export's
//!   contract is mpedb's own decoder, that the Rust caller meets the round trip's `requires`, and
//!   mpedb's order and round-trip properties for these key parts.
#[path = "../../rust/shim.rs"]
pub mod shim;
#[path = "../../rust/spec.rs"]
pub mod spec;
#[path = "../../rust/layout_check.rs"]
mod layout_check;
#[cfg(kani)]
mod obligations;
#[cfg(kani)]
mod props;
