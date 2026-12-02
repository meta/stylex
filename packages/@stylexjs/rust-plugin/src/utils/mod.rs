pub(crate) mod diagnostics;
pub(crate) mod frame_capture;
pub(crate) mod frontend;
#[cfg(feature = "node")]
pub(crate) mod host;
#[cfg(feature = "node")]
pub(crate) mod js_host;
mod parser;
pub(crate) mod syntax;
mod transform;

pub use parser::{debug_bind, debug_parse, normalize_js};
#[doc(hidden)]
pub use transform::phase_timing;
#[cfg(feature = "node")]
pub(crate) use transform::{isolated, transform_with_host};
pub use transform::{
    process_metadata_to_css, transform_file, transform_source, transform_source_with_host,
    transform_source_with_resolver, transform_source_without_fast_path,
};
