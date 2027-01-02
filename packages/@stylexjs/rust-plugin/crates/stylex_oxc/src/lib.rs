//! oxs, a StyleX compiler on oxc.
//! Each file goes through `parse`, `imports`, two `transform` passes and `emit`.

pub mod api;
pub mod builtins;
pub mod code_cache;
pub mod code_frame;
pub mod compiler_thread;
pub mod css;
pub mod diagnostics;
pub mod early;
pub mod emit;
pub mod eval;
pub mod fscache;
pub mod fx;
pub mod host;
pub mod imports;
pub mod limits;
pub mod nesting;
pub(crate) mod nodepath;
pub mod options;
pub mod parse;
pub mod resolve;
pub mod sourcemap;
pub mod stages;
pub mod transform;
pub mod value;

pub use host::transform_json;
pub use stylesheet::{ProcessStylexRulesConfig, RuleEntry, UseLayers};
pub use stylex_stylesheet as stylesheet;
