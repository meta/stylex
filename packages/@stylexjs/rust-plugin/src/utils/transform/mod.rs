// The vendored StyleX core (crates/stylex-transform) compiles the module; this
// root parses it with the bounded native frontend, runs the core, and emits the
// result through the source-preserving emitter.
mod core_options;
mod edits;
mod fast_path;
mod gate;
mod options;
mod prepared;
mod render;

use anyhow::{anyhow, Result};
use indexmap::IndexMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use std::cell::RefCell;
use std::sync::Arc;
use stylex_structures::import_resolver::{DebugFileNamer, ImportResolver};
use stylex_structures::plugin_pass::PluginPass;
use stylex_structures::stylex_env::{EnvEntry, HostEnvironment};

use stylex_frontend_oxc::Dialect;
use stylex_oxc_ast::{
    allocator::Allocator,
    ast::{Program, Statement},
    source::SourceFile,
    FileName,
};
use stylex_transform::StyleXTransform;
use stylex_types::enums::data_structures::injectable_style::InjectableStyleBaseKind;

use crate::shared::{StyleXTransformOptions, TransformOutput};
use crate::stylesheet::{process_stylex_rules, ProcessStylexRulesConfig, RuleEntry, RuleFields};
use crate::utils::parser::{dialect_for_file, SourceType};

use prepared::Prepared;
use render::Verify;

pub(crate) use render::print_program;

/// Stack every later pass may use: the parser bounds input nesting, but the
/// core, rendering, postflight checks and AST destruction all recurse over the
/// accepted tree.
const TRANSFORM_STACK_SIZE: usize = 512 * 1024 * 1024;

pub fn transform_source(
    source: &str,
    filename: &str,
    options: &StyleXTransformOptions,
) -> Result<TransformOutput> {
    transform_on_large_stack(source, filename, options, Host::default())
}

/// The same transform with the no-change fast path disabled, so the ordinary
/// pipeline runs whatever the module holds. For the fast path's equivalence
/// tests only: it is not reachable through any option, the Node addon or the
/// Babel plugin, so nothing a caller configures can select it.
#[doc(hidden)]
pub fn transform_source_without_fast_path(
    source: &str,
    filename: &str,
    options: &StyleXTransformOptions,
) -> Result<TransformOutput> {
    transform_on_large_stack(
        source,
        filename,
        options,
        Host {
            ordinary_pipeline: true,
            ..Host::default()
        },
    )
}

/// The Node addon's entry point: `options` are the raw serialized options and
/// `env` holds the host's live `env` values.
#[cfg_attr(not(feature = "node"), allow(dead_code))]
pub(crate) fn transform_with_host(
    source: &str,
    filename: &str,
    options: &serde_json::Value,
    host: Option<HostEnvironment>,
    env: IndexMap<String, EnvEntry>,
    resolver: Option<Rc<dyn ImportResolver>>,
    debug_file_namer: Option<Rc<dyn DebugFileNamer>>,
) -> Result<TransformOutput> {
    let options: StyleXTransformOptions = serde_json::from_value(options.clone())
        .map_err(|error| anyhow!("invalid StyleX options: {error}"))?;
    transform_on_large_stack(
        source,
        filename,
        &options,
        Host {
            environment: host,
            env,
            resolver,
            debug_file_namer,
            ordinary_pipeline: false,
        },
    )
}

/// The Rust-API counterpart of [`transform_with_host`] for embedders (and
/// tests) that provide their own host: `env` holds the host's `env` values and
/// `resolver` resolves theme imports the way the host's configuration does.
pub fn transform_source_with_host(
    source: &str,
    filename: &str,
    options: &StyleXTransformOptions,
    host: HostEnvironment,
    env: IndexMap<String, EnvEntry>,
    resolver: Option<Rc<dyn ImportResolver>>,
) -> Result<TransformOutput> {
    transform_on_large_stack(
        source,
        filename,
        options,
        Host {
            environment: Some(host),
            env,
            resolver,
            debug_file_namer: None,
            ordinary_pipeline: false,
        },
    )
}

/// The transform with theme imports, canonical file names and `rewriteAliases`
/// answered by `resolver` (an embedder's module resolution, such as a
/// bundler's view of the filesystem) and no host environment.
pub fn transform_source_with_resolver(
    source: &str,
    filename: &str,
    options: &StyleXTransformOptions,
    resolver: Rc<dyn ImportResolver>,
) -> Result<TransformOutput> {
    transform_on_large_stack(
        source,
        filename,
        options,
        Host {
            resolver: Some(resolver),
            ..Host::default()
        },
    )
}

/// Runs `work` with the compiler's per-thread state of its own, restoring the
/// caller's afterwards. A host callback can start a transform, or call back
/// into compiled code, while another transform is running on the same thread;
/// neither may see or change the other's error, warning or evaluation state.
/// Every transform runs isolated; hosts wrap their re-entrant operations too.
pub(crate) fn isolated<R>(work: impl FnOnce() -> R) -> R {
    // Kept aside and restored (on unwind too): the evaluation budget, the span
    // of the last reported error, and the warning collection. The stderr
    // suppression guard restores the caller's flag itself, and the uid
    // generators the core uses belong to its per-file state.
    stylex_evaluator::with_isolated_evaluation(|| {
        stylex_macros::stylex_error::with_isolated_error_state(|| warnings::isolated(work))
    })
}

/// Whether an import source names a theme file (`*.stylex`, with or without a
/// code extension), as the Babel plugin's `matchesFileSuffix('.stylex')` does.
pub(super) fn is_theme_import(source: &str) -> bool {
    const SUFFIXES: [&str; 7] = ["", ".js", ".ts", ".tsx", ".jsx", ".mjs", ".cjs"];
    SUFFIXES
        .iter()
        .any(|extension| source.ends_with(&format!(".stylex{extension}")))
}

/// The Babel plugin's `rewriteAliases`: at the end of the transform, a theme
/// import is rewritten to the relative path it resolves to through the
/// configured aliases. Returns the span of each rewritten source literal and
/// its new value, for the emitter (which rewrites only that literal).
fn rewrite_alias_imports<'a>(
    allocator: &'a Allocator,
    program: &mut Program<'a>,
    filename: &str,
    rewriter: &dyn ImportResolver,
) -> Result<Vec<(stylex_oxc_ast::span::Span, String)>> {
    let mut rewritten_sources = Vec::new();
    for item in program.body.iter_mut() {
        let Statement::ImportDeclaration(import) = item else {
            continue;
        };
        let Some(source) = import.source.value.as_str().map(str::to_owned) else {
            continue;
        };
        if !is_theme_import(&source) {
            continue;
        }
        let rewritten = rewriter
            .rewrite_alias_import(&source, filename)
            .map_err(|error| anyhow!(error))?;
        if let Some(rewritten) = rewritten.filter(|rewritten| *rewritten != source) {
            // Replace only the authored specifier literal; named and bare
            // imports retain the same source-owned declaration and trivia.
            let span = import.source.span;
            import.source = stylex_oxc_ast::ast::StringLiteral::new(
                span,
                stylex_oxc_ast::str::JSStr::from_str_in(&rewritten, &allocator),
                None,
                &stylex_oxc_ast::AstBuilder::new(allocator),
            );
            rewritten_sources.push((span, rewritten));
        }
    }
    Ok(rewritten_sources)
}

/// Per-phase wall time of the transforms on this thread, for benchmarks.
#[doc(hidden)]
pub mod phase_timing {
    use std::cell::Cell;
    pub const PARSE: usize = 0;
    pub const BIND: usize = 1;
    pub const CORE: usize = 2;
    pub const EMIT: usize = 3;
    thread_local! {
        static TOTALS: Cell<[u64; 4]> = const { Cell::new([0; 4]) };
    }
    pub(crate) fn add(phase: usize, started: std::time::Instant) {
        let elapsed = started.elapsed().as_nanos() as u64;
        TOTALS.with(|totals| {
            let mut value = totals.get();
            value[phase] += elapsed;
            totals.set(value);
        });
    }
    /// Nanoseconds per phase (parse, bind, core, emit) since the last call.
    pub fn take() -> [u64; 4] {
        TOTALS.with(|totals| totals.replace([0; 4]))
    }
}

/// What an embedding host contributes to a transform.
#[derive(Default)]
struct Host {
    environment: Option<HostEnvironment>,
    env: IndexMap<String, EnvEntry>,
    resolver: Option<Rc<dyn ImportResolver>>,
    debug_file_namer: Option<Rc<dyn DebugFileNamer>>,
    /// Skip the no-change fast path (equivalence tests only).
    ordinary_pipeline: bool,
}

fn transform_on_large_stack(
    source: &str,
    filename: &str,
    options: &StyleXTransformOptions,
    host: Host,
) -> Result<TransformOutput> {
    // Embedders call this from threads of any size (a 512 KiB worker thread is
    // common), so the whole transform runs on a stack known to fit the deepest
    // input the parser accepts. On a thread that already has that much room
    // (the Node addon's compiler thread) this is a no-op; elsewhere the thread
    // keeps the stack it maps for its later transforms. The Node addon
    // marshals JavaScript calls to the JS thread, so no JS frame ever runs on
    // this stack.
    let per_file = PerFile::read(options);
    crate::utils::parser::check_parser_values(per_file.parser, per_file.front_end)?;
    // Looking options up in the cache (and preparing them on a miss) recurses
    // once per level of option data, at most `prepared::CACHED_DEPTH` deep. With
    // `PREPARE_STACK` left that runs here, so a file the gate passes over needs
    // no stack switch; otherwise everything runs on the large stack.
    let roomy = stylex_stack::remaining_stack().is_some_and(|left| left >= PREPARE_STACK);
    if roomy {
        if let Some(prepared) = prepared::cached(options) {
            return transform_prepared(source, filename, per_file, host, &prepared);
        }
    }
    large_stack(|| {
        // Option data nested deeper, or larger, than the cache keeps is
        // prepared, used and freed here, as before the cache.
        let prepared =
            prepared::cached(options).unwrap_or_else(|| Rc::new(prepared::prepare(options)));
        transform_prepared(source, filename, per_file, host, &prepared)
    })
}

/// The stack the options cache may use on the caller's thread (see
/// `transform_on_large_stack`).
const PREPARE_STACK: usize = 1 << 20;

/// Runs `work` with the stack the transform needs (see `transform_on_large_stack`).
fn large_stack<R>(work: impl FnOnce() -> R) -> R {
    stylex_stack::with_large_stack(TRANSFORM_STACK_SIZE / 2, TRANSFORM_STACK_SIZE, work)
}

fn transform_prepared(
    source: &str,
    filename: &str,
    per_file: PerFile<'_>,
    host: Host,
    prepared: &Prepared,
) -> Result<TransformOutput> {
    // What the host lends the transform is freed on the large stack (its drop
    // may recurse), also when this returns early.
    let mut host = HostGuard(Some(host));
    let (dialect, source_type) = parse_options(&per_file, filename)?;
    prepared
        .params
        .as_ref()
        .map_err(|error| anyhow!(error.clone()))?;
    let ordinary_pipeline = host.0.as_ref().is_some_and(|host| host.ordinary_pipeline);
    // A file the compiler cannot act on is returned as it is, unparsed.
    if !ordinary_pipeline
        && prepared
            .gate
            .as_ref()
            .is_some_and(|gate| !gate.may_match(source))
    {
        // Composing an input map walks it recursively.
        return match per_file.maps().1 {
            Some(_) => large_stack(|| unchanged(source, filename, per_file, prepared)),
            None => unchanged(source, filename, per_file, prepared),
        };
    }
    let params = prepared.params.clone().map_err(|error| anyhow!(error))?;
    let host = host.0.take().expect("the host is held until here");
    render::install_core_hooks();
    let file = File {
        source,
        filename,
        per_file,
        prepared,
        dialect,
        source_type,
    };
    large_stack(|| {
        isolated(|| {
            with_arena(|arena| {
                stylex_state::callback_scope::with_callback_scope(arena, |allocator, scope| {
                    transform_on_stack(allocator, scope, file, params, host)
                })
            })
        })
    })
}

/// Frees a host the transform did not take on the large stack, unless it lends
/// nothing (the default host of `transform_source`).
struct HostGuard(Option<Host>);

impl Drop for HostGuard {
    fn drop(&mut self) {
        let Some(host) = self.0.take() else {
            return;
        };
        let lends = host.environment.is_some()
            || !host.env.is_empty()
            || host.resolver.is_some()
            || host.debug_file_namer.is_some();
        if lends {
            large_stack(move || drop(host));
        }
    }
}

/// One transform's input: the caller's options (read for the per-file keys)
/// and their prepared form.
#[derive(Clone, Copy)]
struct File<'s> {
    source: &'s str,
    filename: &'s str,
    per_file: PerFile<'s>,
    prepared: &'s Prepared,
    dialect: Dialect,
    source_type: SourceType,
}

/// The per-file option values a transform reads (and `parser`), found in one
/// pass over the caller's options.
#[derive(Clone, Copy, Default)]
struct PerFile<'o> {
    parser: Option<&'o serde_json::Value>,
    front_end: Option<&'o serde_json::Value>,
    syntax: Option<&'o serde_json::Value>,
    source_type: Option<&'o serde_json::Value>,
    source_file_name: Option<&'o serde_json::Value>,
    input_source_map: Option<&'o serde_json::Value>,
    source_maps: Option<&'o serde_json::Value>,
}

impl<'o> PerFile<'o> {
    fn read(options: &'o StyleXTransformOptions) -> Self {
        let mut found = Self::default();
        for (name, value) in &options.additional_options {
            let slot = match name.as_str() {
                "parser" => &mut found.parser,
                "__frontEnd" => &mut found.front_end,
                "__syntax" => &mut found.syntax,
                "__sourceType" => &mut found.source_type,
                "__sourceFileName" => &mut found.source_file_name,
                "inputSourceMap" => &mut found.input_source_map,
                "sourceMaps" => &mut found.source_maps,
                _ => continue,
            };
            *slot = Some(value);
        }
        found
    }

    /// Whether the caller asked for a source map, and the input map to compose.
    fn maps(&self) -> (bool, Option<&'o serde_json::Value>) {
        (
            self.source_maps
                .and_then(|value| value.as_bool())
                .unwrap_or(false),
            self.input_source_map.filter(|map| map.is_object()),
        )
    }
}

/// The output for a module the compiler leaves as it is.
fn unchanged(
    source: &str,
    filename: &str,
    per_file: PerFile<'_>,
    prepared: &Prepared,
) -> Result<TransformOutput> {
    let (maps, input_map) = per_file.maps();
    let emitted = render::emit_verbatim(source, filename, maps || input_map.is_some())?;
    let emitted = render::compose_input_source_map(emitted, input_map)?;
    Ok(TransformOutput {
        code: emitted.code,
        metadata_stylex: Vec::new(),
        source_map: maps.then_some(emitted.map),
        errors: prepared.errors.clone(),
        warnings: Vec::new(),
    })
}

thread_local! {
    /// The arena this thread's transforms parse into, kept between files and reset before
    /// each (`Allocator::reset` keeps its largest chunk). A transform nested in another one
    /// (a host callback that compiles a file) finds it taken and uses a fresh arena.
    static ARENA: RefCell<Option<Rc<Allocator>>> = const { RefCell::new(None) };
}

/// Runs `work` with this thread's arena, reset. Nothing `work` returns can borrow the arena
/// (the output is owned). Compiler callbacks the host keeps hold the arena
/// (`stylex_state::callback_scope`): an arena they hold is left to them, and the next
/// transform gets a fresh one.
fn with_arena<R>(work: impl FnOnce(&Rc<Allocator>) -> R) -> R {
    struct Return(Option<Rc<Allocator>>);
    impl Drop for Return {
        fn drop(&mut self) {
            let Some(mut arena) = self.0.take() else {
                return;
            };
            // Shared with compiler functions the host holds: theirs now.
            if Rc::get_mut(&mut arena).is_none() {
                return;
            }
            // A nested transform's arena is dropped; the outer one is put back.
            let _ = ARENA.try_with(|slot| {
                let mut slot = slot.borrow_mut();
                if slot.is_none() {
                    *slot = Some(arena);
                }
            });
        }
    }
    let mut arena = ARENA
        .try_with(|slot| slot.borrow_mut().take())
        .ok()
        .flatten()
        .unwrap_or_default();
    match Rc::get_mut(&mut arena) {
        Some(allocator) => allocator.reset(),
        None => arena = Rc::default(),
    }
    let guard = Return(Some(arena));
    work(
        guard
            .0
            .as_ref()
            .expect("the arena is held for the transform"),
    )
}

fn parse_options(per_file: &PerFile<'_>, filename: &str) -> Result<(Dialect, SourceType)> {
    // Integrations that already chose a grammar or source type for a file (a
    // bundler's extracted `<script lang="ts">`, Babel's `sourceType`) pass it.
    let dialect = match per_file.syntax {
        None => dialect_for_file(filename),
        Some(syntax) => match syntax.as_str() {
            Some("flow") => dialect_for_file("file.js"),
            Some("typescript") => dialect_for_file("file.ts"),
            Some("tsx") => dialect_for_file("file.tsx"),
            _ => {
                return Err(anyhow!(
                    "__syntax must be \"flow\", \"typescript\" or \"tsx\""
                ))
            }
        },
    };
    let source_type = match per_file.source_type {
        None => SourceType::Module,
        Some(source_type) => match source_type.as_str() {
            Some("module") => SourceType::Module,
            Some("script") => SourceType::Script,
            Some("unambiguous") => SourceType::Unambiguous,
            _ => {
                return Err(anyhow!(
                    "__sourceType must be \"module\", \"script\" or \"unambiguous\""
                ))
            }
        },
    };
    Ok((dialect, source_type))
}

fn metadata_entry(rule: &stylex_types::structures::meta_data::MetaData) -> RuleEntry {
    let (ltr, rtl, const_key, const_val) = match rule.get_style() {
        InjectableStyleBaseKind::Regular(style) => {
            (style.ltr.clone(), style.rtl.clone(), None, None)
        }
        InjectableStyleBaseKind::Const(style) => (
            style.ltr.clone(),
            style.rtl.clone(),
            Some(style.const_key.clone()),
            Some(
                serde_json::from_str(&style.const_value)
                    .unwrap_or_else(|_| serde_json::Value::String(style.const_value.clone())),
            ),
        ),
    };
    RuleEntry(
        rule.get_class_name().to_owned(),
        RuleFields {
            ltr,
            rtl,
            const_key,
            const_val,
        },
        *rule.get_priority(),
    )
}

/// Warnings the core logs where the Babel plugin calls `console.warn`. They are
/// collected per transform and returned as `warnings`; the host prints them.
mod warnings {
    use std::cell::RefCell;

    // Modules whose warnings the Babel plugin reports to the user (as
    // `[stylex] <message>`). Other core log output is diagnostic only.
    const REPORTED_TARGETS: &[&str] =
        &["stylex_transform::shared::utils::core::flat_map_expanded_shorthands"];

    thread_local! {
        static COLLECTED: RefCell<Option<Vec<String>>> = const { RefCell::new(None) };
    }

    struct Collector;

    impl log::Log for Collector {
        fn enabled(&self, metadata: &log::Metadata) -> bool {
            metadata.level() <= log::Level::Warn
        }

        fn log(&self, record: &log::Record) {
            if record.level() > log::Level::Warn
                || !REPORTED_TARGETS
                    .iter()
                    .any(|target| record.target().starts_with(target))
            {
                return;
            }
            COLLECTED.with(|collected| {
                if let Some(warnings) = collected.borrow_mut().as_mut() {
                    warnings.push(format!("[stylex] {}", record.args()));
                }
            });
        }

        fn flush(&self) {}
    }

    /// Runs `work`, returning what it produced and the warnings it reported.
    pub(super) fn collect<T>(work: impl FnOnce() -> T) -> (T, Vec<String>) {
        static INSTALLED: std::sync::Once = std::sync::Once::new();
        INSTALLED.call_once(|| {
            // An embedder that installed its own logger keeps it; warnings then
            // go there instead of into the result.
            if log::set_logger(&Collector).is_ok() {
                log::set_max_level(log::LevelFilter::Warn);
            }
        });
        let (result, warnings) = with_collector(Some(Vec::new()), work);
        (result, warnings.unwrap_or_default())
    }

    /// Runs `work` with `collector` in place of the caller's collection, which
    /// is restored afterwards, on unwind too. Returns what `work` produced and
    /// what the collector gathered.
    fn with_collector<T>(
        collector: Option<Vec<String>>,
        work: impl FnOnce() -> T,
    ) -> (T, Option<Vec<String>>) {
        struct Restore(Option<Option<Vec<String>>>);
        impl Drop for Restore {
            fn drop(&mut self) {
                if let Some(previous) = self.0.take() {
                    COLLECTED.with(|collected| *collected.borrow_mut() = previous);
                }
            }
        }
        let mut restore = Restore(Some(
            COLLECTED.with(|collected| collected.replace(collector)),
        ));
        let result = work();
        let previous = restore.0.take().unwrap_or_default();
        let gathered = COLLECTED.with(|collected| collected.replace(previous));
        (result, gathered)
    }

    /// Runs `work` with no warning collection of the caller's in reach: what
    /// an operation nested in another transform reports is not the outer
    /// transform's warning.
    pub(super) fn isolated<T>(work: impl FnOnce() -> T) -> T {
        with_collector(None, work).0
    }
}

/// Leaves a panic the transform catches silent (the default hook would print
/// every StyleX error to stderr before it is reported as an exception).
fn install_quiet_panic_hook() {
    static INSTALLED: std::sync::Once = std::sync::Once::new();
    INSTALLED.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if !stylex_macros::stylex_error::is_panic_stderr_suppressed() {
                previous(info);
            }
        }));
    });
}

/// The message the core reported, without its `[StyleX]` prefix, the object
/// key path it prepends, or the location line it appends: the Babel plugin
/// reports the message alone and the host adds the file name and code frame.
fn core_error(
    panic: &Box<dyn std::any::Any + Send>,
    find_declaration: impl FnOnce(&str) -> Option<(u32, u32)>,
) -> anyhow::Error {
    // The message exactly as the core raised it (trailing blank lines are part
    // of some of the Babel plugin's messages); otherwise the first line of the
    // panic text without its prefix and key path.
    let text = stylex_macros::stylex_error::format_panic_message(panic);
    // A message recorded for an error the core caught itself is not this one.
    let recorded = stylex_macros::stylex_error::take_panic_message()
        .filter(|message| text.contains(message.trim_end()));
    let message = recorded.unwrap_or_else(|| {
        let first = text.lines().next().unwrap_or_default();
        let message = first
            .strip_prefix(stylex_constants::logger::STYLEX_LOG_PREFIX)
            .unwrap_or(first)
            .trim_start();
        message.rsplit(" > ").next().unwrap_or(message).to_owned()
    });
    let message = message.as_str();
    // An error the Babel plugin throws as a plain `Error` has no code frame.
    let plain = stylex_macros::stylex_error::take_panic_plain();
    if plain {
        let _ = stylex_macros::stylex_error::take_panic_span();
        let _ = stylex_macros::stylex_error::take_panic_declaration();
        return crate::utils::diagnostics::Diagnostic::plain(message.to_owned()).into_error();
    }
    // A refusal about a binding is framed at the binding's declaration in the
    // authored module, as the Babel plugin frames `binding.path`.
    let declaration = stylex_macros::stylex_error::take_panic_declaration()
        .and_then(|name| find_declaration(&name))
        .filter(|span| *span != (0, 0));
    // The node the core reported the error at, when it named one.
    let recorded_span = stylex_macros::stylex_error::take_panic_span();
    let span = declaration.unwrap_or(recorded_span.unwrap_or((0, 0)));
    let dummy = span == (0, 0);
    if dummy && recorded_span.is_none() {
        return crate::utils::diagnostics::Diagnostic::plain(message.to_owned()).into_error();
    }
    let message = message
        .strip_suffix('\n')
        .filter(|body| {
            !dummy && *body == stylex_constants::constants::evaluation_errors::PATH_WITHOUT_NODE
        })
        .unwrap_or(message);
    crate::utils::diagnostics::Diagnostic::syntax(message.to_owned(), span).into_error()
}

fn transform_on_stack<'a>(
    allocator: &'a Allocator,
    scope: stylex_state::callback_scope::CallbackScope<'a>,
    file: File<'_>,
    mut params: stylex_structures::stylex_options::StyleXOptionsParams,
    host: Host,
) -> Result<TransformOutput> {
    let File {
        source,
        filename,
        per_file,
        prepared,
        dialect,
        source_type,
    } = file;
    let ordinary_pipeline = host.ordinary_pipeline;
    let options = &prepared.options;
    params.env = Some(host.env);
    params.host_environment = host.environment;
    let rewriter = options
        .rewrite_aliases
        .then(|| host.resolver.clone())
        .flatten();
    params.import_resolver = host.resolver;
    params.debug_file_namer = host.debug_file_namer;

    let (maps, input_map) = per_file.maps();

    let started = std::time::Instant::now();
    let text: &str = allocator.alloc_str(source);
    let parsed = crate::utils::parser::parse(allocator, text, dialect, source_type)?;
    let flow = parsed.flow;
    let mut program = parsed.program;
    let resolved_source_type = match parsed.source_type {
        stylex_frontend_oxc::SourceType::Script => SourceType::Script,
        _ => SourceType::Module,
    };
    phase_timing::add(phase_timing::PARSE, started);
    // Option validation is never skipped, and a file that passed the pre-parse
    // gate is always parsed (grammar errors and resource bounds included). Only a
    // conservative no-change proof bypasses the core and the emitter;
    // matching/unused/type-only imports stay slow.
    if !ordinary_pipeline && !fast_path::may_transform(&program, options) {
        return unchanged(source, filename, per_file, prepared);
    }

    let started = std::time::Instant::now();
    let typescript = matches!(dialect, Dialect::TypeScript | Dialect::Tsx);
    let bindings = stylex_frontend_oxc::bind::Bindings::new(&program, typescript);
    stylex_frontend_oxc::bind::write_contexts(&program, &bindings);
    // Flow input read through Flow's parser: its types back as opaque types, and
    // SWC's spans (after binding, which sees the JavaScript).
    let flow_restored = flow.is_some();
    let restored = flow
        .as_ref()
        .map(|flow| stylex_frontend_oxc::flow_ast::apply(&mut program, allocator, text, flow));
    // The `;`s the Flow rewrite left as statement guards are authored text.
    let kept_empty_statements: rustc_hash::FxHashSet<u32> = flow
        .as_ref()
        .map(|flow| {
            let facts = &flow.facts;
            facts
                .semicolons
                .iter()
                .map(|(at, _)| *at)
                .chain(facts.prologue_guards.iter().copied())
                .collect()
        })
        .unwrap_or_default();
    phase_timing::add(phase_timing::BIND, started);

    // The authored program, copied before the core rewrites it, for the emitter
    // and error frames.
    let authored = render::Authored::new(allocator, text, &program, flow.as_ref().zip(restored));

    let top_level_spans: Vec<_> = program
        .body
        .iter()
        .map(stylex_oxc_ast::span::GetSpan::span)
        .collect();

    // The Babel adapter passes `__sourceFileName: ''` for a file Babel has
    // no name for; the core then sees the empty name the Babel plugin
    // works with (`currentFile.opts.filename || ''`).
    let unnamed = per_file.source_file_name.and_then(|value| value.as_str()) == Some("");
    let plugin_pass = PluginPass {
        // The core asks for the working directory only when it needs it.
        cwd: None,
        filename: FileName::Real(PathBuf::from(if unnamed { "" } else { filename })),
    };
    // The core reports a StyleX error by panicking with its message; the
    // panic is caught here and becomes the error the Babel plugin throws.
    install_quiet_panic_hook();
    let _ = stylex_macros::stylex_error::take_panic_span();
    let _ = stylex_macros::stylex_error::take_panic_plain();
    let _ = stylex_macros::stylex_error::take_panic_message();
    let _ = stylex_macros::stylex_error::take_panic_declaration();
    let started = std::time::Instant::now();
    let source_file = SourceFile::new(FileName::Real(PathBuf::from(filename)), source);
    let (compiled, core_warnings) = warnings::collect(|| {
        let _quiet = stylex_macros::stylex_error::SuppressPanicStderr::new();
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut core = StyleXTransform::with_params(allocator, plugin_pass, params);
            core.state.set_callback_scope(scope);
            core.state.set_input_source_file(Arc::clone(&source_file));
            core.kept_empty_statements = kept_empty_statements.clone();
            if let Some(flow) = &flow {
                core.state.flow_type_value_names = flow
                    .facts
                    .type_value_refs
                    .iter()
                    .filter_map(|range| text.get(range.start as usize..range.end as usize))
                    .map(str::to_owned)
                    .collect();
            }
            // Spans index `text` (Flow input read through Flow's parser is left out:
            // its program was rewritten after the parse).
            if !flow_restored {
                core.site_text = Some(text);
            }
            core.transform_program(&mut program);
            core.state.replay_queued_evaluation_effects();
            let metadata = core
                .state
                .reported_rules()
                .iter()
                .map(metadata_entry)
                .collect::<Vec<_>>();
            (metadata, std::mem::take(&mut core.emit_log))
        }))
    });
    phase_timing::add(phase_timing::CORE, started);
    let (metadata_stylex, emit_log) = match compiled {
        Ok(compiled) => compiled,
        Err(panic) => {
            return Err(core_error(&panic, |name| {
                let program = authored.program().ok()?;
                let span = stylex_diagnostics::declaration_span::find_declaration_span(
                    program,
                    &name.into(),
                );
                Some((span.start, span.end))
            }))
        }
    };

    let alias_rewrites = match rewriter.as_deref().filter(|_| !unnamed) {
        Some(rewriter) => rewrite_alias_imports(allocator, &mut program, filename, rewriter)?,
        None => Vec::new(),
    };

    let started = std::time::Instant::now();
    let emit_options = render::EmitOptions {
        source_map: maps || input_map.is_some(),
        verify: prepared.verify,
        file_name: filename,
        dialect,
        source_type: resolved_source_type,
    };
    let emitted = render::emit_program(
        allocator,
        source,
        &program,
        &top_level_spans,
        &emit_log,
        &alias_rewrites,
        &authored,
        emit_options,
    )?;
    phase_timing::add(phase_timing::EMIT, started);
    // A map from an earlier transform of this file composes with ours, so
    // the result maps to the original source.
    let emitted = render::compose_input_source_map(emitted, input_map)?;
    let source_map = maps.then_some(emitted.map);
    Ok(TransformOutput {
        code: emitted.code,
        metadata_stylex,
        errors: prepared.errors.clone(),
        warnings: core_warnings,
        source_map,
    })
}

/// When the emitter reparses its output to check it reproduces the compiled
/// module: the internal `__verifyOutput` option (`true` always, `false`
/// never), else `STYLEX_VERIFY_OUTPUT` (`1`, `0` or `auto`), else only when some change
/// went through the general planner rather than the transform's log
/// ([`Verify::Unguided`]). The test scripts set `STYLEX_VERIFY_OUTPUT=1`.
fn verify_output(options: &StyleXTransformOptions) -> Verify {
    let always = |on: bool| if on { Verify::Always } else { Verify::Never };
    if let Some(value) = options
        .additional_options
        .get("__verifyOutput")
        .and_then(|value| value.as_bool())
    {
        return always(value);
    }
    // Read once per process.
    static FROM_ENV: std::sync::OnceLock<Option<std::ffi::OsString>> = std::sync::OnceLock::new();
    match FROM_ENV.get_or_init(|| std::env::var_os("STYLEX_VERIFY_OUTPUT")) {
        Some(value) if value == "auto" => Verify::Unguided,
        Some(value) => always(value != "0"),
        None => Verify::Unguided,
    }
}

pub fn transform_file(
    path: impl AsRef<Path>,
    options: &StyleXTransformOptions,
) -> Result<TransformOutput> {
    let path = path.as_ref();
    let source = fs::read_to_string(path)?;
    transform_source(&source, &path.to_string_lossy(), options)
}

pub fn process_metadata_to_css(metadata_stylex: &[RuleEntry]) -> String {
    process_stylex_rules(metadata_stylex, Some(&ProcessStylexRulesConfig::default()))
}

#[cfg(test)]
mod isolation_tests {
    use super::{isolated, warnings};

    const REPORTED: &str = "stylex_transform::shared::utils::core::flat_map_expanded_shorthands";

    #[test]
    fn only_the_unlocated_hole_frame_changes_dummy_fault_error_kind() {
        use stylex_diagnostics::code_frame::{build_code_frame_error, unlocated_hole_fault};
        use stylex_oxc_ast::{
            allocator::{Allocator, Box},
            ast::{Expression, NullLiteral, ThisExpression},
            span::SPAN,
            AstBuilder,
        };
        let allocator = Allocator::default();
        let b = AstBuilder::new(&allocator);
        for (fault, kind) in [
            (unlocated_hole_fault(&b), "SyntaxError"),
            (
                Expression::NullLiteral(Box::new_in(NullLiteral::new(SPAN, &b), &b)),
                "Error",
            ),
            (
                Expression::ThisExpression(Box::new_in(ThisExpression::new(SPAN, &b), &b)),
                "Error",
            ),
        ] {
            isolated(|| {
                let mut state =
                    stylex_state::state_manager::StateManager::new(&allocator, Default::default());
                let _quiet = stylex_macros::stylex_error::SuppressPanicStderr::new();
                let message = "unlocated diagnostic\n";
                let payload = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    stylex_macros::stylex_panic!(
                        "{}",
                        build_code_frame_error(&fault, &fault, message, &mut state)
                    );
                }))
                .unwrap_err();
                let error = super::core_error(&payload, |_| None);
                let diagnostic = crate::utils::diagnostics::from_error(&error);
                assert_eq!(diagnostic.name, kind);
                assert_eq!(diagnostic.message, message);
                assert!(diagnostic.range.is_none());
            });
        }
    }

    #[test]
    fn a_framed_hole_message_keeps_the_base_separator_only() {
        use stylex_constants::constants::evaluation_errors::PATH_WITHOUT_NODE;
        use stylex_diagnostics::code_frame::build_code_frame_error;
        use stylex_oxc_ast::{
            allocator::{Allocator, Box},
            ast::{Expression, NullLiteral},
            span::Span,
            AstBuilder,
        };
        let allocator = Allocator::default();
        let b = AstBuilder::new(&allocator);
        for (message, expected) in [
            (
                format!("{PATH_WITHOUT_NODE}\n"),
                PATH_WITHOUT_NODE.to_owned(),
            ),
            (
                "other diagnostic\n\n".to_owned(),
                "other diagnostic\n\n".to_owned(),
            ),
        ] {
            isolated(|| {
                let fault =
                    Expression::NullLiteral(Box::new_in(NullLiteral::new(Span::new(1, 2), &b), &b));
                let mut state =
                    stylex_state::state_manager::StateManager::new(&allocator, Default::default());
                let _quiet = stylex_macros::stylex_error::SuppressPanicStderr::new();
                let payload = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    stylex_macros::stylex_panic!(
                        "{}",
                        build_code_frame_error(&fault, &fault, &message, &mut state)
                    );
                }))
                .unwrap_err();
                let diagnostic =
                    crate::utils::diagnostics::from_error(&super::core_error(&payload, |_| None));
                assert_eq!(diagnostic.name, "SyntaxError");
                assert_eq!(diagnostic.message, expected);
                assert!(diagnostic.range.is_some());
            });
        }
    }

    #[test]
    fn a_nested_operation_keeps_the_outer_warnings_and_error_span() {
        let ((), outer) = warnings::collect(|| {
            log::warn!(target: REPORTED, "outer before");
            stylex_macros::stylex_error::record_panic_span(10, 20);
            let unwound = std::panic::catch_unwind(|| {
                isolated(|| {
                    log::warn!(target: REPORTED, "nested");
                    stylex_macros::stylex_error::record_panic_span(1, 2);
                    panic!("nested failure");
                })
            });
            assert!(unwound.is_err());
            log::warn!(target: REPORTED, "outer after");
            assert_eq!(
                stylex_macros::stylex_error::take_panic_span(),
                Some((10, 20))
            );
        });
        assert_eq!(outer, ["[stylex] outer before", "[stylex] outer after"]);
    }

    #[test]
    fn a_nested_transform_collects_its_own_warnings() {
        let ((), outer) = warnings::collect(|| {
            let ((), nested) =
                isolated(|| warnings::collect(|| log::warn!(target: REPORTED, "nested")));
            assert_eq!(nested, ["[stylex] nested"]);
        });
        assert!(outer.is_empty());
    }
}
