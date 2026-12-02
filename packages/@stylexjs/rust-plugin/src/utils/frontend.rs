//! Front-end selection. The compiler core consumes the IR (`swc_ecma_ast`
//! data); a front end produces it from text (parse) and turns generated IR
//! back into text (print). See `docs/oxc-front-end.md`.
//!
//! The front end for a transform is chosen by the `parser` option (`"swc"` or
//! `"oxc"`; `__frontEnd` is an older spelling), else the `STYLEX_PARSER`
//! environment variable (or the older `STYLEX_FRONT_END`), else the default:
//! SWC when the SWC front end is built (cargo feature `frontend-swc`), else
//! oxc. Every parse during that transform (the input, and the emitter's
//! reparse of its own output) uses the same front end. Naming a front end the
//! build does not include, or an unknown one, is an error.

use std::cell::Cell;

use swc_core::common::{comments::SingleThreadedComments, Mark, SourceFile};
use swc_core::ecma::ast::Module;

#[cfg(feature = "frontend-oxc")]
use crate::utils::parser::parser_limits::{self, Parsed};
use crate::utils::parser::parser_modes::SourceType;
#[cfg(not(feature = "frontend-swc"))]
use crate::utils::syntax::Syntax;
#[cfg(feature = "frontend-swc")]
use swc_ecma_parser::Syntax;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrontEnd {
    Swc,
    Oxc,
}

impl Default for FrontEnd {
    fn default() -> Self {
        DEFAULT
    }
}

#[cfg(feature = "frontend-swc")]
const DEFAULT: FrontEnd = FrontEnd::Swc;
#[cfg(not(feature = "frontend-swc"))]
const DEFAULT: FrontEnd = FrontEnd::Oxc;

impl FrontEnd {
    pub(crate) fn parse(name: &str) -> Option<Self> {
        match name {
            "swc" => Some(Self::Swc),
            "oxc" => Some(Self::Oxc),
            _ => None,
        }
    }

    /// Whether this build includes the front end.
    pub(crate) fn is_built(self) -> bool {
        match self {
            Self::Swc => cfg!(feature = "frontend-swc"),
            Self::Oxc => cfg!(feature = "frontend-oxc"),
        }
    }

    /// The message for selecting a front end this build does not include.
    pub(crate) fn not_built(self) -> String {
        match self {
            Self::Swc => {
                "parser \"swc\": the SWC front end is not part of this build (cargo feature \
                 `frontend-swc`)"
            }
            Self::Oxc => {
                "parser \"oxc\": the oxc front end is not part of this build (cargo feature \
                 `frontend-oxc`)"
            }
        }
        .to_owned()
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Swc => "swc",
            Self::Oxc => "oxc",
        }
    }

    /// The front ends this build includes, default first.
    pub(crate) fn available() -> Vec<Self> {
        let mut available = vec![DEFAULT];
        available.extend(
            [Self::Swc, Self::Oxc]
                .into_iter()
                .filter(|front_end| *front_end != DEFAULT && front_end.is_built()),
        );
        available
    }

    /// The front end for a transform with `options` (see the module docs).
    pub(crate) fn select(
        options: &serde_json::Map<String, serde_json::Value>,
    ) -> anyhow::Result<Self> {
        let named = ["parser", "__frontEnd"]
            .into_iter()
            .find_map(|key| options.get(key).filter(|value| !value.is_null()));
        let front_end = match named {
            Some(name) => name.as_str().and_then(Self::parse).ok_or_else(|| {
                anyhow::anyhow!("options.parser must be \"swc\" or \"oxc\", got {name}")
            })?,
            None => match ["STYLEX_PARSER", "STYLEX_FRONT_END"]
                .into_iter()
                .find_map(|key| {
                    std::env::var(key)
                        .ok()
                        .filter(|value| !value.is_empty())
                        .map(|value| (key, value))
                })
            {
                Some((key, value)) => Self::parse(&value).ok_or_else(|| {
                    anyhow::anyhow!("{key} must be \"swc\" or \"oxc\", got {value:?}")
                })?,
                None => DEFAULT,
            },
        };
        if !front_end.is_built() {
            return Err(anyhow::anyhow!(front_end.not_built()));
        }
        Ok(front_end)
    }
}

thread_local! {
    static CURRENT: Cell<FrontEnd> = const { Cell::new(DEFAULT) };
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
    /// The input nests past the oxc front end's stack bounds. With the SWC
    /// parser built, it takes the file and reports SWC's own diagnostic.
    pub resource_limit: bool,
}

/// Flow input the oxc front end did not read and the SWC Flow parser read
/// instead (process-wide count, for parity reports). Input both reject is
/// not counted.
static FLOW_FALLBACKS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

pub(crate) fn record_flow_fallback() {
    FLOW_FALLBACKS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

/// How many parses fell back to the SWC Flow parser so far.
pub fn flow_fallbacks() -> usize {
    FLOW_FALLBACKS.load(std::sync::atomic::Ordering::Relaxed)
}

/// Whether a failed oxc parse of input in this grammar falls back to SWC. An
/// oxc-only build has nothing to fall back to.
pub(crate) fn falls_back(syntax: Syntax) -> bool {
    cfg!(feature = "frontend-swc") && matches!(syntax, Syntax::Flow(_))
}

/// Whether this failed oxc parse falls back to SWC: Flow input the oxc front
/// end rejects or does not support (SWC's parser then gives its own answer),
/// input past the oxc front end's stack bounds, and, in any grammar, a raw
/// `>` or `}` in JSX text. Babel 7 accepts those (SWC reports them as
/// recovered errors the root ignores); oxc stops there.
pub(crate) fn falls_back_for(syntax: Syntax, failure: &ParseFailure) -> bool {
    falls_back(syntax)
        || (cfg!(feature = "frontend-swc")
            && (failure.resource_limit
                || failure.message.contains("Did you mean `{'>'}`")
                || failure.message.contains("Did you mean `{'}'}`")))
}

/// The message for Flow input the oxc front end does not support, in a build
/// without the SWC Flow parser.
pub(crate) fn flow_needs_swc(syntax: Syntax, message: String) -> String {
    if cfg!(feature = "frontend-swc")
        || !matches!(syntax, Syntax::Flow(_))
        || !message.ends_with("is not supported by the oxc front end")
    {
        return message;
    }
    format!(
        "{message} (the SWC Flow parser is not part of this build: it was built without cargo \
         feature `frontend-swc`)"
    )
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

/// A module the oxc front end produced, and whether its identifiers carry
/// binding contexts already.
pub(crate) struct OxcModule {
    pub module: Module,
    pub source_type: SourceType,
    pub bound: bool,
}

#[cfg(not(feature = "frontend-oxc"))]
pub(crate) fn parse_module_oxc(
    _file: &SourceFile,
    _comments: &SingleThreadedComments,
    _syntax: Syntax,
    _mode: SourceType,
    _bind: Option<(Mark, Mark)>,
    _printed: bool,
) -> Result<OxcModule, ParseFailure> {
    Err(ParseFailure {
        message: FrontEnd::Oxc.not_built(),
        start: 0,
        end: 0,
        resource_limit: false,
    })
}

/// Parses `file` with the oxc front end, under the same stack and nesting
/// bounds as the SWC parser. With `bind` the front end binds identifiers when
/// it can (see `stylex_frontend_oxc::parse_module`). `printed` says the
/// source is the compiler's own output, which skips the oxc front end's
/// input checks (see `stylex_frontend_oxc::parse_printed_module`).
#[cfg(feature = "frontend-oxc")]
pub(crate) fn parse_module_oxc(
    file: &SourceFile,
    comments: &SingleThreadedComments,
    syntax: Syntax,
    mode: SourceType,
    bind: Option<(Mark, Mark)>,
    printed: bool,
) -> Result<OxcModule, ParseFailure> {
    stacker::maybe_grow(
        parser_limits::PARSER_STACK_RED_ZONE,
        parser_limits::PARSER_STACK_SIZE,
        || {
            let parsed = if printed {
                stylex_frontend_oxc::parse_printed_module(
                    file,
                    comments,
                    dialect(syntax),
                    source_type(mode),
                )
                .map(|(module, actual)| (module, actual, false))
            } else {
                stylex_frontend_oxc::parse_module(
                    file,
                    comments,
                    dialect(syntax),
                    source_type(mode),
                    bind,
                )
            };
            let (module, actual, bound) = parsed.map_err(|error| ParseFailure {
                resource_limit: error.is_resource_limit(),
                // SWC's text for input past its parser stack, which an
                // oxc-only build reports as its own.
                message: if error.is_resource_limit() {
                    parser_limits::stack_limit_message()
                } else {
                    error.message
                },
                start: error.start,
                end: error.end,
            })?;
            let mut check = parser_limits::NestingCheck::default();
            module.check_nesting(&mut check);
            if let Some(error) = check.exceeded {
                let start = error.span.lo.0.saturating_sub(file.start_pos.0) as usize;
                let end = error.span.hi.0.saturating_sub(file.start_pos.0) as usize;
                return Err(ParseFailure {
                    message: error.message(),
                    start,
                    end,
                    resource_limit: false,
                });
            }
            let actual = match actual {
                stylex_frontend_oxc::SourceType::Script => SourceType::Script,
                _ => SourceType::Module,
            };
            Ok(OxcModule {
                module,
                source_type: actual,
                bound,
            })
        },
    )
}

/// Prints a whole module with the oxc printer as SWC's codegen does with
/// `Config::default()` and no comments: the shebang, then each item.
#[cfg(feature = "frontend-oxc")]
pub(crate) fn print_module_oxc(module: &swc_core::ecma::ast::Module) -> anyhow::Result<String> {
    let mut out = String::new();
    if let Some(shebang) = &module.shebang {
        out.push_str("#!");
        out.push_str(shebang);
        out.push('\n');
    }
    for item in &module.body {
        // Each item prints with its line break.
        out.push_str(&stylex_frontend_oxc::print::print_module_item(item)?);
    }
    Ok(out)
}

/// Installs the core's parsing and printing hooks (`stylex_utils::front_end`)
/// for a build without the SWC front end. With SWC the core uses SWC itself.
pub(crate) fn install_core_hooks() {
    #[cfg(all(feature = "frontend-oxc", not(feature = "frontend-swc")))]
    stylex_utils::front_end::install(stylex_utils::front_end::FrontEndHooks {
        parse_module: core_hooks::parse_module,
        print_module: core_hooks::print_module,
    });
}

#[cfg(all(feature = "frontend-oxc", not(feature = "frontend-swc")))]
mod core_hooks {
    use stylex_utils::front_end::PrintStyle;
    use swc_core::common::{comments::SingleThreadedComments, sync::Lrc, SourceFile};
    use swc_core::ecma::ast::Module;

    /// A code frame's reparse: TypeScript, with JSX unless the extension is
    /// TypeScript-only, as the core's SWC path parses it.
    pub(super) fn parse_module(file: &Lrc<SourceFile>, filename: &str) -> Result<Module, String> {
        let dialect = if stylex_utils::swc::admits_jsx(std::path::Path::new(filename)) {
            stylex_frontend_oxc::Dialect::Tsx
        } else {
            stylex_frontend_oxc::Dialect::TypeScript
        };
        let comments = SingleThreadedComments::default();
        stylex_frontend_oxc::parse_module(
            file,
            &comments,
            dialect,
            stylex_frontend_oxc::SourceType::Module,
            None,
        )
        .map(|(module, _, _)| module)
        .map_err(|error| error.message)
    }

    /// The oxc printer has one layout, SWC's `Config::default()`. That is
    /// what `Default` and `Readable` print; `Minified` (value serialization)
    /// prints the same layout, not minified.
    pub(super) fn print_module(module: &Module, _style: PrintStyle) -> Result<String, String> {
        super::print_module_oxc(module).map_err(|error| error.to_string())
    }
}
