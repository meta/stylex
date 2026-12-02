//! Native StyleX compiler, matching the JavaScript Babel plugin.

mod shared;
mod stylesheet;
mod utils;

#[cfg(all(feature = "node", not(test)))]
mod node;
// The addon's global allocator (see `swc_malloc` in Cargo.toml).
#[cfg(any(feature = "node", feature = "bench-mimalloc"))]
use swc_malloc as _;

pub use shared::{ImportSource, RuntimeInjectionOption, StyleXTransformOptions, TransformOutput};
pub use stylesheet::{
    process_stylex_rules, process_stylex_rules_checked, LayersConfig, ProcessStylexRulesConfig,
    RuleEntry, RuleFields, UseLayers,
};
/// How an embedder answers theme imports and canonical file names
/// (`transform_source_with_resolver`).
pub use stylex_structures::import_resolver::ImportResolver;
pub use utils::diagnostics::{from_error as diagnostic_from_error, Diagnostic, DiagnosticRange};
#[doc(hidden)]
pub use utils::transform_source_without_fast_path;
#[cfg(feature = "node")]
pub(crate) use utils::transform_with_host;
#[doc(hidden)]
pub use utils::phase_timing;
pub use utils::{
    normalize_js, process_metadata_to_css, transform_file, transform_source,
    transform_source_with_host, transform_source_with_resolver,
};

/// The values of the `parser` option, the default first. The oxc front end is
/// the only parser; `parser: "swc"` fails with a message saying so.
pub fn available_parsers() -> Vec<&'static str> {
    utils::parser::PARSERS.to_vec()
}
