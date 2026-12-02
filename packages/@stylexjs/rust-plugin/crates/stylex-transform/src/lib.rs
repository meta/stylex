#![cfg_attr(coverage_nightly, feature(coverage_attribute))]

pub(crate) mod ast_ext;
pub mod shared;
pub mod transform;

/// Re-export for simpler usage in other crates
pub use transform::{EmitLog, StyleXTransform, StyleXTransformBuilder};

#[cfg(test)]
mod tests;
