//! Parsing helpers for the front end's tests.

#![allow(dead_code)]

use oxc_allocator::Allocator;
use stylex_frontend_oxc::{Dialect, ParseError, SourceType, parse_program};

/// Parses with the front end's checks in `source_type` mode. Returns the
/// resolved source type.
pub fn oxc_program(
  src: &str,
  dialect: Dialect,
  source_type: SourceType,
) -> Result<SourceType, String> {
  oxc_parse(src, dialect, source_type).map_err(|error| error.message)
}

/// Parses as a module. Input past the compiler's bounds (parsed only to
/// report its nesting budget) is a resource-limit error here.
pub fn oxc_module_check(src: &str, dialect: Dialect) -> Result<(), ParseError> {
  oxc_parse(src, dialect, SourceType::Module).map(|_| ())
}

fn oxc_parse(
  src: &str,
  dialect: Dialect,
  source_type: SourceType,
) -> Result<SourceType, ParseError> {
  let allocator = Allocator::default();
  let parsed = parse_program(&allocator, src, dialect, source_type)?;
  if parsed.past_bounds {
    return Err(ParseError::resource_limit(0, src.len()));
  }
  Ok(parsed.source_type)
}
