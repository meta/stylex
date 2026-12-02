//! Front-end selection. The compiler core consumes the IR (`swc_ecma_ast`
//! data); a front end produces it from text (parse) and turns generated IR
//! back into text (print). See `docs/oxc-front-end.md`.
//!
//! The front end for a transform is chosen by the `__frontEnd` option
//! (`"swc"` or `"oxc"`), else the `STYLEX_FRONT_END` environment variable,
//! else SWC. Every parse during that transform (the input, and the emitter's
//! reparse of its own output) uses the same front end.

use std::cell::Cell;

use swc_core::common::{comments::SingleThreadedComments, SourceFile, Spanned};
use swc_core::ecma::ast::Module;
use swc_ecma_parser::Syntax;

use crate::utils::parser::parser_limits::{self, Parsed};
use crate::utils::parser::parser_modes::SourceType;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FrontEnd {
    #[default]
    Swc,
    Oxc,
}

impl FrontEnd {
    pub(crate) fn parse(name: &str) -> Option<Self> {
        match name {
            "swc" => Some(Self::Swc),
            "oxc" => Some(Self::Oxc),
            _ => None,
        }
    }

    /// `STYLEX_FRONT_END`, else SWC.
    pub(crate) fn from_env() -> Self {
        std::env::var("STYLEX_FRONT_END")
            .ok()
            .and_then(|name| Self::parse(&name))
            .unwrap_or_default()
    }
}

thread_local! {
    static CURRENT: Cell<FrontEnd> = const { Cell::new(FrontEnd::Swc) };
}

pub(crate) fn current() -> FrontEnd {
    CURRENT.with(Cell::get)
}

/// Runs `work` with `front_end` selected, restoring the caller's selection
/// afterwards (on unwind too).
pub(crate) fn with_front_end<R>(front_end: FrontEnd, work: impl FnOnce() -> R) -> R {
    struct Restore(FrontEnd);
    impl Drop for Restore {
        fn drop(&mut self) {
            CURRENT.with(|current| current.set(self.0));
        }
    }
    let _restore = Restore(CURRENT.with(|current| current.replace(front_end)));
    work()
}

/// A parse failure with its byte range in the source.
pub(crate) struct ParseFailure {
    pub message: String,
    pub start: usize,
    pub end: usize,
}

/// Flow input that oxc rejected and the SWC Flow parser handled instead
/// (process-wide count, for parity reports).
static FLOW_FALLBACKS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

pub(crate) fn record_flow_fallback() {
    FLOW_FALLBACKS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

/// How many parses fell back to the SWC Flow parser so far.
pub fn flow_fallbacks() -> usize {
    FLOW_FALLBACKS.load(std::sync::atomic::Ordering::Relaxed)
}

/// Whether a failed oxc parse of input in this grammar falls back to SWC.
pub(crate) fn falls_back(syntax: Syntax) -> bool {
    matches!(syntax, Syntax::Flow(_))
}

#[cfg(feature = "frontend-oxc")]
fn dialect(syntax: Syntax) -> stylex_frontend_oxc::Dialect {
    match syntax {
        Syntax::Es(_) => stylex_frontend_oxc::Dialect::JavaScript,
        Syntax::Flow(_) => stylex_frontend_oxc::Dialect::Flow,
        Syntax::Typescript(ts) if ts.tsx => stylex_frontend_oxc::Dialect::Tsx,
        Syntax::Typescript(_) => stylex_frontend_oxc::Dialect::TypeScript,
    }
}

#[cfg(feature = "frontend-oxc")]
fn source_type(source_type: SourceType) -> stylex_frontend_oxc::SourceType {
    match source_type {
        SourceType::Module => stylex_frontend_oxc::SourceType::Module,
        SourceType::Script => stylex_frontend_oxc::SourceType::Script,
        SourceType::Unambiguous => stylex_frontend_oxc::SourceType::Unambiguous,
    }
}

#[cfg(not(feature = "frontend-oxc"))]
pub(crate) fn parse_module_oxc(
    _file: &SourceFile,
    _comments: &SingleThreadedComments,
    _syntax: Syntax,
    _mode: SourceType,
) -> Result<(Module, SourceType), ParseFailure> {
    Err(ParseFailure {
        message: "the oxc front end is not built (cargo feature `frontend-oxc`)".into(),
        start: 0,
        end: 0,
    })
}

/// Parses `file` with the oxc front end, under the same stack and nesting
/// bounds as the SWC parser.
#[cfg(feature = "frontend-oxc")]
pub(crate) fn parse_module_oxc(
    file: &SourceFile,
    comments: &SingleThreadedComments,
    syntax: Syntax,
    mode: SourceType,
) -> Result<(Module, SourceType), ParseFailure> {
    stacker::maybe_grow(
        parser_limits::PARSER_STACK_RED_ZONE,
        parser_limits::PARSER_STACK_SIZE,
        || {
            let (module, actual) = stylex_frontend_oxc::parse_module(
                file,
                comments,
                dialect(syntax),
                source_type(mode),
            )
            .map_err(|error| ParseFailure {
                message: error.message,
                start: error.start,
                end: error.end,
            })?;
            let mut check = parser_limits::NestingCheck::default();
            module.check_nesting(&mut check);
            if let Some(error) = check.exceeded {
                let start = error.span().lo.0.saturating_sub(file.start_pos.0) as usize;
                let end = error.span().hi.0.saturating_sub(file.start_pos.0) as usize;
                return Err(ParseFailure {
                    message: error.kind().msg().into_owned(),
                    start,
                    end,
                });
            }
            let actual = match actual {
                stylex_frontend_oxc::SourceType::Script => SourceType::Script,
                _ => SourceType::Module,
            };
            Ok((module, actual))
        },
    )
}
