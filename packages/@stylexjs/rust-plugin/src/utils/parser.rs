//! Parsing with the oxc front end (`stylex_frontend_oxc`), the compiler's
//! only parser.
//!
//! The grammar comes from the file name: TypeScript (`.ts`, `.mts`, `.cts`;
//! `.tsx` with JSX), else JavaScript with JSX, read as Flow (oxc parses Flow
//! input as JavaScript and reports Flow-only syntax as a parse error).

use anyhow::{anyhow, Result};
use stylex_frontend_oxc::{Dialect, ParseError, ParsedProgram};
use stylex_oxc_ast::allocator::Allocator;

use crate::utils::diagnostics::{Diagnostic, DiagnosticRange};

/// Stack the parser may use, grown on demand before parsing.
pub(crate) const PARSER_STACK_RED_ZONE: usize = PARSER_STACK_SIZE;
pub(crate) const PARSER_STACK_SIZE: usize = 256 * 1024 * 1024;

/// How a file's top level is parsed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SourceType {
    #[default]
    Module,
    Script,
    Unambiguous,
}

impl SourceType {
    fn front_end(self) -> stylex_frontend_oxc::SourceType {
        match self {
            SourceType::Module => stylex_frontend_oxc::SourceType::Module,
            SourceType::Script => stylex_frontend_oxc::SourceType::Script,
            SourceType::Unambiguous => stylex_frontend_oxc::SourceType::Unambiguous,
        }
    }
}

/// The grammar of a file, by its name.
pub(crate) fn dialect_for_file(filename: &str) -> Dialect {
    if filename.ends_with(".tsx") {
        Dialect::Tsx
    } else if [".ts", ".mts", ".cts"]
        .iter()
        .any(|extension| filename.ends_with(extension))
    {
        Dialect::TypeScript
    } else {
        Dialect::Flow
    }
}

/// The message for input past the parser's nesting bounds (SWC's text,
/// which the Babel-facing tests expect).
pub(crate) fn stack_limit_message() -> String {
    "Unexpected token `compiler syntax nesting/complexity exceeds the parser stack`. Expected \
     bounded syntax (split deeply nested statements or chained expressions)"
        .to_owned()
}

fn parse_failure(error: ParseError) -> anyhow::Error {
    let message = if error.is_resource_limit() {
        stack_limit_message()
    } else {
        error.message
    };
    Diagnostic::parse(
        message,
        DiagnosticRange {
            start: error.start,
            end: error.end,
        },
    )
    .into_error()
}

/// Parses `source` into `allocator`, on a stack large enough for the deepest
/// input the bounds accept. A failure is a parse diagnostic.
pub(crate) fn parse<'a>(
    allocator: &'a Allocator,
    source: &'a str,
    dialect: Dialect,
    source_type: SourceType,
) -> Result<ParsedProgram<'a>> {
    stacker::maybe_grow(PARSER_STACK_RED_ZONE, PARSER_STACK_SIZE, || {
        let parsed =
            stylex_frontend_oxc::parse_program(allocator, source, dialect, source_type.front_end())
                .map_err(parse_failure)?;
        if let Some(error) = super::nesting::check(&parsed.program) {
            return Err(Diagnostic::parse(
                error.message(),
                DiagnosticRange {
                    start: error.span.start as usize,
                    end: error.span.end as usize,
                },
            )
            .into_error());
        }
        if parsed.past_bounds {
            // Past the walk's bounds yet within every nesting budget: the parser stack.
            let end = source.len();
            return Err(Diagnostic::parse(
                stack_limit_message(),
                DiagnosticRange { start: end, end },
            )
            .into_error());
        }
        Ok(parsed)
    })
}

/// Parses code the compiler printed (no input bounds or early errors).
pub(crate) fn parse_printed<'a>(
    allocator: &'a Allocator,
    source: &'a str,
    dialect: Dialect,
    source_type: SourceType,
) -> Result<ParsedProgram<'a>> {
    stacker::maybe_grow(PARSER_STACK_RED_ZONE, PARSER_STACK_SIZE, || {
        stylex_frontend_oxc::parse_printed_program(
            allocator,
            source,
            dialect,
            source_type.front_end(),
        )
        .map_err(parse_failure)
    })
}

/// The values of the `parser` option this build accepts, default first.
pub(crate) const PARSERS: &[&str] = &["oxc"];

/// Checks the `parser` option (`__frontEnd` is an older spelling) and the
/// `STYLEX_PARSER` environment variable (or the older `STYLEX_FRONT_END`).
/// Only `"oxc"` is accepted; the SWC front end was removed.
pub(crate) fn check_parser(options: &serde_json::Map<String, serde_json::Value>) -> Result<()> {
    let removed = |source: &str| {
        anyhow!(
            "{source} \"swc\": the SWC front end was removed from the StyleX compiler; the only \
             parser is \"oxc\" (omit the option)"
        )
    };
    let named = ["parser", "__frontEnd"]
        .into_iter()
        .find_map(|key| options.get(key).filter(|value| !value.is_null()));
    if let Some(name) = named {
        return match name.as_str() {
            Some("oxc") => Ok(()),
            Some("swc") => Err(removed("options.parser")),
            _ => Err(anyhow!("options.parser must be \"oxc\", got {name}")),
        };
    }
    if let Some((key, value)) = ["STYLEX_PARSER", "STYLEX_FRONT_END"]
        .into_iter()
        .find_map(|key| {
            std::env::var(key)
                .ok()
                .filter(|value| !value.is_empty())
                .map(|value| (key, value))
        })
    {
        return match value.as_str() {
            "oxc" => Ok(()),
            "swc" => Err(removed(key)),
            _ => Err(anyhow!("{key} must be \"oxc\", got {value:?}")),
        };
    }
    Ok(())
}

/// Parses `code` and prints it back with the compiler's printer (SWC's
/// codegen layout), for comparing generated code in tests.
pub fn normalize_js(code: &str, filename: &str) -> Result<String> {
    let allocator = Allocator::default();
    let parsed = parse(&allocator, code, dialect_for_file(filename), SourceType::Module)?;
    crate::utils::transform::print_program(&parsed.program)
}
