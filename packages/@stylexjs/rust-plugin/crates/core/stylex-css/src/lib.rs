//! The StyleX CSS core: value normalization, LTR/RTL, priorities and shorthand tables, plus the
//! constants, options and helpers they share. Carved from the previous version (see
//! crates/core/NOTICE.md).

pub mod constants;
pub mod css;
pub mod enums;
pub mod macros;
pub mod order;
pub mod postcss_value_parser;
pub mod regex;
pub mod structures;
pub mod types;
pub mod utils;
pub mod values;
