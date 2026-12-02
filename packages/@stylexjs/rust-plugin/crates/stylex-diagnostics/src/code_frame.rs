use anyhow::Error;
use log::{debug, warn};
use smallvec::SmallVec;
use std::{
  cell::{Cell, RefCell},
  fs,
  io::Write,
  panic::{self, AssertUnwindSafe, UnwindSafe},
  path::Path,
  sync::{Arc, Once, OnceLock},
};
use stylex_ast::ast::convertors::{convert_concat_to_tpl_expr, convert_simple_tpl_to_str_expr};
use stylex_macros::{panic_macros::__stylex_panic, stylex_error::StyleXError};
use stylex_oxc_ast::{
  AstBuilder, Atom, CloneKeep, DUMMY_SP, FileName, SourceFile,
  allocator::{Allocator, GetAllocator, TakeIn, Vec as ArenaVec},
  ast::*,
  ctxt::is_dummy,
  parser::Parser,
  span::{ContentEq, GetSpan, SourceType, Span},
  visit::{Visit, VisitMut, walk, walk_mut},
};

use crate::{
  declaration_span::find_declaration_span, state::DiagnosticState, strip_types::StripTypes,
};
use stylex_regex::regex::URL_REGEX;
use stylex_state_index::key_span_index::{CallLookup, NamespaceKeyQuery};
pub use stylex_utils::front_end::PrintStyle;
use stylex_utils::{
  front_end,
  hash::{stable_hash_spanned, stable_hash_wide},
  node_kind::source_type_for_file,
};

/// One diagnostic's view of a file: the source text the frame quotes, with its lines.
///
/// Spans are oxc offsets into that text. Line numbers come from its line index, so a frame
/// answers the same line SWC's source map did for the same text and span.
pub struct CodeFrame {
  source_file: Arc<SourceFile>,
}

/// What a code frame reports, handed to the renderer a host installs with
/// [`install_code_frame_renderer`].
///
/// The fields are the parts SWC's terminal emitter drew: the error at a span of the source, a
/// warning line, and a note repeating the message's links.
#[derive(Clone, Debug)]
pub struct CodeFrameReport {
  /// The text the span indexes.
  pub source_file: Arc<SourceFile>,
  /// Where the error is, or a dummy span when the position is unknown.
  pub span: Span,
  /// The error message, prefixed with `[StyleX] `.
  pub message: String,
  /// The warning that the line number may only be a placeholder.
  pub warning: &'static str,
  /// A newline, then every link in the message, one per line.
  pub note: String,
}

/// The warning every frame carries.
const PLACEHOLDER_LINE_WARNING: &str = "Line number isn't real, it's just a placeholder, Please check the actual line number in your editor.";

static RENDERER: OnceLock<fn(&CodeFrameReport)> = OnceLock::new();
static DIAGNOSTIC_PANIC_HOOK: Once = Once::new();

thread_local! {
  static SUPPRESS_DIAGNOSTIC_PANIC_HOOK: Cell<bool> = const { Cell::new(false) };
  /// The source file this thread last quoted. A cached answer is quoted from the state's
  /// memoized text, and the debug path asks once per style, so the file and its line index are
  /// built once per text rather than once per lookup.
  static LAST_SOURCE_FILE: RefCell<Option<Arc<SourceFile>>> = const { RefCell::new(None) };
}

/// Installs the process's code frame renderer. The first installation wins; returns whether
/// this one did. Without a renderer, frames are printed plainly to stderr.
pub fn install_code_frame_renderer(render: fn(&CodeFrameReport)) -> bool {
  RENDERER.set(render).is_ok()
}

fn install_diagnostic_panic_hook() {
  DIAGNOSTIC_PANIC_HOOK.call_once(|| {
    let previous_hook = panic::take_hook();
    panic::set_hook(Box::new(move |panic_info| {
      let suppress = SUPPRESS_DIAGNOSTIC_PANIC_HOOK.with(Cell::get);
      if !suppress {
        previous_hook(panic_info);
      }
    }));
  });
}

fn catch_diagnostic_unwind<F, T>(operation: F) -> std::thread::Result<T>
where
  F: FnOnce() -> T + UnwindSafe,
{
  install_diagnostic_panic_hook();

  let previous_suppression = SUPPRESS_DIAGNOSTIC_PANIC_HOOK.with(|suppress| suppress.replace(true));
  let result = panic::catch_unwind(operation);
  SUPPRESS_DIAGNOSTIC_PANIC_HOOK.with(|suppress| suppress.set(previous_suppression));

  result
}

impl CodeFrame {
  pub(crate) fn new(source_file: Arc<SourceFile>) -> Self {
    Self { source_file }
  }

  /// The text this frame quotes.
  pub fn source_file(&self) -> &Arc<SourceFile> {
    &self.source_file
  }

  /// The report for an error at `span`, as SWC's handler built the diagnostic.
  pub(crate) fn create_report(&self, span: Span, message: &str) -> CodeFrameReport {
    let urls = URL_REGEX
      .find_iter(message)
      .filter_map(|m| m.ok().map(|m| m.as_str()))
      .collect::<Vec<_>>();

    CodeFrameReport {
      source_file: self.source_file.clone(),
      span,
      message: format!("[StyleX] {}", message),
      warning: PLACEHOLDER_LINE_WARNING,
      note: format!("\n{}", urls.join("\n")),
    }
  }

  pub(crate) fn get_span_line_number(&self, span: Span) -> usize {
    self.source_file.line_of(span.start)
  }

  /// Renders the diagnostic behind a panic boundary: the code frame is a
  /// best-effort aid, so a renderer that panics must never replace the error
  /// being reported.
  pub(crate) fn emit_error(&self, span: Span, message: &str) {
    let emitted = catch_diagnostic_unwind(AssertUnwindSafe(|| {
      let report = self.create_report(span, message);
      match RENDERER.get() {
        Some(render) => render(&report),
        None => render_plain(&report),
      }
    }));

    if emitted.is_err() {
      warn!("Failed to emit the code frame for error: {}", message);
    }
  }

  /// Like `get_span_line_number`, but behind the same panic boundary as
  /// `emit_error`, and `None` for dummy spans ("location unknown") and spans
  /// past the end of the text.
  pub fn try_get_span_line_number(&self, span: Span) -> Option<usize> {
    if is_dummy(span) || span.start as usize > self.source_file.src.len() {
      return None;
    }

    catch_diagnostic_unwind(AssertUnwindSafe(|| self.get_span_line_number(span))).ok()
  }
}

/// Writes `report` to stderr in the layout of SWC's emitter, without colors.
fn render_plain(report: &CodeFrameReport) {
  let mut out = format!("error: {}\n", report.message);

  if let Some((line, column, text, width)) = located_line(report) {
    let gutter = " ".repeat(line.to_string().len());
    out.push_str(&format!(
      "{gutter}--> {}:{line}:{column}\n",
      report.source_file.name
    ));
    out.push_str(&format!("{gutter} |\n"));
    out.push_str(&format!("{line} | {text}\n"));
    out.push_str(&format!(
      "{gutter} | {}{}\n",
      " ".repeat(column - 1),
      "^".repeat(width)
    ));
    out.push_str(&format!("{gutter} |\n"));
    out.push_str(&format!("{gutter} = warning: {}\n", report.warning));
    out.push_str(&format!("{gutter} = note: {}\n", report.note));
  } else {
    out.push_str(&format!("  = warning: {}\n", report.warning));
    out.push_str(&format!("  = note: {}\n", report.note));
  }

  let _ = std::io::stderr().write_all(out.as_bytes());
}

/// The 1-based line, 1-based character column, line text and underline width of the report's
/// span, when it lies on character boundaries of the text.
fn located_line(report: &CodeFrameReport) -> Option<(usize, usize, &str, usize)> {
  if is_dummy(report.span) {
    return None;
  }

  let file = &report.source_file;
  let line = file.line_of(report.span.start);
  let line_start = file.lines.line_start(line)? as usize;
  let rest = file.src.get(line_start..)?;
  let text = rest.split(['\n', '\r']).next().unwrap_or("");
  let before = file.src.get(line_start..report.span.start as usize)?;
  let end = (report.span.end as usize).min(line_start + text.len());
  let covered = file
    .src
    .get(report.span.start as usize..end.max(report.span.start as usize))?;

  Some((
    line,
    before.chars().count() + 1,
    text,
    covered.chars().count().max(1),
  ))
}

fn read_source_file(file_name: &FileName) -> Result<String, std::io::Error> {
  match file_name {
    FileName::Real(path) => fs::read_to_string(path),
    FileName::Custom(path) => fs::read_to_string(path),
    FileName::Anon => Err(std::io::Error::other("Unsupported file name type")),
  }
}

/// The source file for `text`, reusing the one this thread last quoted when `text` is that
/// file's own text.
///
/// The comparison is by address. The cache holds the file, so its text cannot be freed and its
/// address reused while it is cached, and the state hands back the text of the file it was
/// given, not a copy.
fn source_file_for_text(file_name: &FileName, text: &str) -> Arc<SourceFile> {
  LAST_SOURCE_FILE.with(|last| {
    let mut last = last.borrow_mut();

    if let Some(file) = last.as_ref()
      && file.name == *file_name
      && std::ptr::eq(file.src.as_ptr(), text.as_ptr())
      && file.src.len() == text.len()
    {
      return file.clone();
    }

    let file = SourceFile::new(file_name.clone(), text);
    *last = Some(file.clone());
    file
  })
}

/// Makes `file` the one [`source_file_for_text`] reuses.
fn remember_source_file(file: &Arc<SourceFile>) {
  LAST_SOURCE_FILE.with(|last| *last.borrow_mut() = Some(file.clone()));
}

/// Diagnostic-only sentinel for Babel's absent array-element path. An empty
/// sequence cannot be an authored expression and never becomes an evaluated value.
pub fn unlocated_hole_fault<'a>(b: &AstBuilder<'a>) -> Expression<'a> {
  Expression::new_sequence_expression(DUMMY_SP, ArenaVec::new_in(b), b)
}

/// Records where the error about to be raised is reported, for a host that
/// renders its own code frame: the fault's span (oxc offsets into the
/// compiled file), and the binding whose declaration the refusal framed (see
/// [`frame_declaration_of`]).
fn record_fault<'a>(fault_expression: &Expression<'a>, state: &impl DiagnosticState<'a>) {
  if matches!(fault_expression, Expression::SequenceExpression(seq) if is_dummy(seq.span) && seq.expressions.is_empty())
  {
    stylex_macros::stylex_error::report_panic_at(0, 0);
    return;
  }
  let span = fault_expression.span();
  if !is_dummy(span) {
    stylex_macros::stylex_error::record_panic_span(span.start, span.end);
  }
  if let Some(name) = framed_declaration_of(fault_expression, state) {
    stylex_macros::stylex_error::record_panic_declaration(name.as_str());
  }
}

pub fn build_code_frame_error<'a, 'm>(
  wrapped_expression: &Expression<'a>,
  fault_expression: &Expression<'a>,
  error_message: &'m str,
  state: &mut impl DiagnosticState<'a>,
) -> &'m str {
  record_fault(fault_expression, state);
  capture_error_frame(wrapped_expression, fault_expression, error_message, state);
  // A host that catches the error renders its own code frame from the
  // recorded span; nothing is printed to stderr then.
  if stylex_macros::stylex_error::is_panic_stderr_suppressed() {
    return error_message;
  }
  match get_span_from_source_code(wrapped_expression, fault_expression, state) {
    Ok((code_frame, span)) => {
      code_frame.emit_error(span, error_message);
    },
    Err(error) => warn_no_code_frame(&error, state.get_filename(), fault_expression),
  }

  error_message
}

/// Reports that the code frame itself could not be built.
///
/// The full expression is only worth printing to somebody who turned debug
/// logging on; everyone else gets the file and a pointer to that switch.
fn warn_no_code_frame(error: &Error, filename: &str, fault_expression: &Expression<'_>) {
  if log::log_enabled!(log::Level::Debug) {
    debug!(
      "Failed to generate code frame error: {:?}. File: {}. Expression: {:?}.",
      error, filename, fault_expression,
    );
  } else {
    warn!(
      "Failed to generate code frame error: {:?}. File: {}. For more information enable debug logging.",
      error, filename,
    );
  }
}

/// Finds the span (source location) of a target expression within the source
/// code. Uses caching to avoid redundant AST traversals for the same
/// expression.
///
/// # Arguments
/// * `wrapped_expression` - The parent expression containing the target
/// * `target_expression` - The specific expression to locate
/// * `state` - Mutable reference to the state manager (for caching)
///
/// # Returns
/// A tuple of (CodeFrame, Span) where the CodeFrame holds the text the span
/// indexes.
pub fn get_span_from_source_code<'a>(
  wrapped_expression: &Expression<'a>,
  target_expression: &Expression<'a>,
  state: &mut impl DiagnosticState<'a>,
) -> Result<(CodeFrame, Span), Error> {
  // Panic boundary: locating a span re-reads, re-prints, and re-parses the
  // module purely to improve diagnostics; a panic anywhere in there must
  // degrade to "no code frame", never abort the compilation.
  let located = locate_span_with_panic_boundary(|| {
    get_span_from_source_code_impl(wrapped_expression, target_expression, state)
  });
  if let (Some(hook), Ok((code_frame, span))) = (FRAME_CAPTURE.get(), located.as_ref()) {
    capture_frame(*hook, code_frame, *span, target_expression, state, None);
  }
  located
}

/// What a frame-capture hook receives (a test hook, see
/// [`install_frame_capture`]): the fault expression, the text the frame
/// quotes, the span found in it (offsets into that text), its line, and for
/// a reported error the message and the frame SWC's emitter prints.
pub struct FrameCapture<'a> {
  pub target: &'a Expr,
  /// The binding whose declaration the frame shows instead (see
  /// [`frame_declaration_of`]).
  pub declaration: Option<&'a str>,
  pub file_name: &'a str,
  pub source: &'a str,
  pub span: Option<(u32, u32)>,
  pub line: Option<usize>,
  pub message: Option<&'a str>,
  pub rendered: Option<&'a str>,
}

static FRAME_CAPTURE: OnceLock<fn(&FrameCapture<'_>)> = OnceLock::new();

/// Installs a hook that sees every located code frame (for comparing the
/// oxc code-frame port with this one). Test use only: with a hook, an error
/// is also located and rendered when the host renders its own frame (into
/// a buffer, nothing is printed).
pub fn install_frame_capture(hook: fn(&FrameCapture<'_>)) {
  let _ = FRAME_CAPTURE.set(hook);
}

fn capture_frame(
  hook: fn(&FrameCapture<'_>),
  code_frame: &CodeFrame,
  span: Span,
  target: &Expr,
  state: &impl DiagnosticState,
  error: Option<(&str, &str)>,
) {
  let Some((_, Some(source))) = state.get_seen_module_source_code() else {
    return;
  };
  let file_name = FileName::Custom(state.get_filename().to_owned());
  let Some(file) = code_frame.registered_source_file(&file_name, source) else {
    return;
  };
  let offsets = (!span.is_dummy() && span.lo >= file.start_pos && span.hi <= file.end_pos)
    .then(|| (span.lo.0 - file.start_pos.0, span.hi.0 - file.start_pos.0));
  let declaration = framed_declaration_of(target, state);
  hook(&FrameCapture {
    target,
    declaration: declaration.as_deref(),
    file_name: state.get_filename(),
    source,
    span: offsets,
    line: offsets.and_then(|_| code_frame.try_get_span_line_number(span)),
    message: error.map(|(message, _)| message),
    rendered: error.map(|(_, rendered)| rendered),
  });
}

/// With a capture hook, locates and renders the frame of a reported error
/// (also when the host renders its own) for the hook.
fn capture_error_frame(
  wrapped_expression: &Expr,
  fault_expression: &Expr,
  error_message: &str,
  state: &mut impl DiagnosticState,
) {
  if let Some(hook) = FRAME_CAPTURE.get()
    && let Ok((code_frame, span)) =
      get_span_from_source_code(wrapped_expression, fault_expression, state)
  {
    let rendered = render_frame(&code_frame, span, error_message);
    capture_frame(
      *hook,
      &code_frame,
      span,
      fault_expression,
      state,
      Some((error_message, &rendered)),
    );
  }
}

/// The frame `emit_error` prints, rendered into a string.
fn render_frame(code_frame: &CodeFrame, span: Span, message: &str) -> String {
  #[derive(Clone, Default)]
  struct Shared(Arc<std::sync::Mutex<Vec<u8>>>);
  impl std::io::Write for Shared {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
      self.0.lock().map_or(Ok(bytes.len()), |mut b| {
        b.extend_from_slice(bytes);
        Ok(bytes.len())
      })
    }
    fn flush(&mut self) -> std::io::Result<()> {
      Ok(())
    }
  }
  let buffer = Shared::default();
  let handler = Handler::with_emitter_writer(
    Box::new(buffer.clone()),
    Some(code_frame.source_map.clone()),
  );
  let frame = CodeFrame {
    source_map: code_frame.source_map.clone(),
    handler,
  };
  let _ = catch_diagnostic_unwind(AssertUnwindSafe(|| {
    frame.create_error(span, message).emit()
  }));
  let bytes = buffer.0.lock().map(|b| b.clone()).unwrap_or_default();
  String::from_utf8_lossy(&bytes).into_owned()
}

/// Runs a span-locating closure behind the diagnostic panic boundary,
/// degrading a panic to a regular "no code frame" error.
fn locate_span_with_panic_boundary(
  locate: impl FnOnce() -> Result<(CodeFrame, Span), Error>,
) -> Result<(CodeFrame, Span), Error> {
  catch_diagnostic_unwind(AssertUnwindSafe(locate)).unwrap_or_else(|payload| {
    let detail = payload
      .downcast_ref::<String>()
      .cloned()
      .or_else(|| payload.downcast_ref::<&str>().map(|s| (*s).to_owned()))
      .unwrap_or_else(|| "<no message>".to_owned());
    Err(anyhow::anyhow!(
      "Panicked while locating the source span for a diagnostic: {detail}"
    ))
  })
}

fn get_span_from_source_code_impl<'a>(
  wrapped_expression: &Expression<'a>,
  target_expression: &Expression<'a>,
  state: &mut impl DiagnosticState<'a>,
) -> Result<(CodeFrame, Span), Error> {
  // A refusal about a binding is reported against that binding's declaration
  // (see `frame_declaration_of`), and the two answers for one expression are
  // different positions, so they are cached under different keys.
  //
  // Hashed once rather than once per branch. The expression's key is the input
  // to both the framed-declaration lookup and to whichever cache key comes out
  // of it, and hashing it twice is a whole-subtree walk. That walk would be
  // paid on every annotation in the module as soon as one refusal has been
  // recorded, which a non-fatal deopt does routinely. A build that recorded none
  // never hashes here at all, which is what `has_framed_declarations` is for.
  let memo = state.diagnostic_memo();
  let expression_key = memo
    .has_framed_declarations()
    .then(|| compute_cache_key(target_expression));
  let framed_declaration = expression_key.and_then(|key| memo.framed_declaration(key).cloned());
  let cache_key = match (expression_key, framed_declaration.as_ref()) {
    (Some(key), Some(name)) => compute_declaration_cache_key(key, name),
    (Some(key), None) => key,
    (None, _) => compute_cache_key(target_expression),
  };

  let cached_span = memo.cached_span(cache_key);
  let file_name = FileName::Custom(state.get_filename().to_owned());

  // Check what a previous lookup remembered first. It saves the AST work below.
  if let Some(cached_span) = cached_span {
    let code_frame = load_code_frame_from_cache_for_state(&file_name, state)?;
    return Ok((code_frame, cached_span));
  }

  let allocator = state.allocator();

  let (source_file, span) = with_memoized_module(
    wrapped_expression,
    target_expression,
    state,
    &file_name,
    |module| match framed_declaration.as_ref() {
      // A name the module does not declare after all falls back to the
      // expression. The declaration search reads the *re-parsed* module, whose
      // text can be the compiled module printed back out rather than the file
      // the reference was resolved against.
      Some(name) => match find_declaration_span(module, name) {
        declaration if is_dummy(declaration) => {
          find_expression_span(allocator, module, target_expression)
        },
        declaration => declaration,
      },
      None => find_expression_span(allocator, module, target_expression),
    },
  )?;

  // Cache the result for future lookups
  state
    .diagnostic_memo_mut()
    .insert_cached_span(cache_key, span);

  Ok((CodeFrame::new(source_file), span))
}

/// Records that the refusal raised on `fault_expression` is about the binding
/// `name`, so [`get_span_from_source_code`] frames that binding's declaration.
///
/// The declaration's own span cannot be handed over instead. It indexes the
/// compiler's source, and the frame's positions are in the reparsed one. See
/// `declaration_span`, which is where the name is turned back into a position.
///
/// Recorded against the expression rather than as a single "current refusal",
/// because a refusal is not always the end of a build. A dynamic style's value
/// falls through to an inline style, and a later diagnostic about something else
/// must not be pointed at this binding.
///
/// The key is [`compute_cache_key`], which hashes the expression *including its
/// spans*. So what reaches the frame has to be the node the refusal was raised
/// on, and not a copy of it. It is: a refusal stores the expression on the
/// evaluation state and every caller hands that same value to the frame. A
/// mismatch is not silent corruption but a silent no-op, and the diagnostic
/// falls back to naming the read, which is what it named before any of this.
pub fn frame_declaration_of<'a>(
  name: &Atom,
  fault_expression: &Expression<'a>,
  state: &mut impl DiagnosticState<'a>,
) {
  state
    .diagnostic_memo_mut()
    .frame_declaration(compute_cache_key(fault_expression), name.clone());
}

/// The binding a refusal on `fault_expression` was recorded against, if one was.
///
/// The read side of [`frame_declaration_of`]. Hashing the expression is what the
/// two have to agree on, so neither spells the key. A build that refused nothing
/// answers without hashing at all.
///
/// `get_span_from_source_code_impl` inlines the same two steps, because it needs
/// the expression's key for the cache key as well.
pub fn framed_declaration_of<'a>(
  fault_expression: &Expression<'a>,
  state: &impl DiagnosticState<'a>,
) -> Option<Atom> {
  let memo = state.diagnostic_memo();

  if !memo.has_framed_declarations() {
    return None;
  }

  memo
    .framed_declaration(compute_cache_key(fault_expression))
    .cloned()
}

/// Computes a cache key for an expression from its structure, spans and
/// contexts included.
///
/// 128 bits, because the read side acts on a hit alone: `cached_span` returns a
/// span and the caller turns it straight into a `file:line`. A collision here is
/// directly observable (a style annotated with another style's line number), so
/// the width is the only thing standing behind it.
fn compute_cache_key(expr: &Expression<'_>) -> u128 {
  stable_hash_spanned(expr)
}

/// The key for the *declaration* answer about an expression, mixed from the
/// expression's own key and the name being framed.
///
/// Separate from [`compute_cache_key`] so the two answers for one expression
/// cannot overwrite each other: the same read is annotated at its own position
/// on the debug path and at its binding's declaration when it is refused.
fn compute_declaration_cache_key(expression_key: u128, name: &Atom) -> u128 {
  stable_hash_wide(&("stylex-declaration-span:v1", expression_key, name))
}

/// Finds the span of a style namespace by its **key** inside the parsed
/// source, instead of matching the namespace's value expression.
///
/// Object keys are static strings that survive value-level code transforms
/// (e.g. compile-time macro expansion done by an earlier loader), so this
/// locates the original source position even when the compiled AST's values
/// no longer textually match the file on disk. That is the case where
/// `find_expression_span` has nothing to match against.
///
/// The call's own argument keys are used to disambiguate between multiple
/// objects containing an identically named property: the candidate object
/// sharing the most sibling keys with the compiled call wins.
///
/// Returns a dummy span when the key cannot be located.
pub fn get_key_span_from_source_code<'a>(
  lookup: &CallLookup<'_, 'a>,
  namespace_key: &str,
  state: &mut impl DiagnosticState<'a>,
) -> Result<(CodeFrame, Span), Error> {
  // Same panic boundary as `get_span_from_source_code`: locating a span is
  // best-effort and must never abort the compilation.
  locate_span_with_panic_boundary(|| {
    get_key_span_from_source_code_impl(lookup, namespace_key, state)
  })
}

fn get_key_span_from_source_code_impl<'a>(
  lookup: &CallLookup<'_, 'a>,
  namespace_key: &str,
  state: &mut impl DiagnosticState<'a>,
) -> Result<(CodeFrame, Span), Error> {
  let query = lookup.query(namespace_key);
  let cache_key = compute_key_span_cache_key(lookup.digest(), &query);
  let file_name = FileName::Custom(state.get_filename().to_owned());

  if let Some(cached_span) = state.diagnostic_memo().cached_span(cache_key) {
    let code_frame = load_code_frame_from_cache_for_state(&file_name, state)?;
    return Ok((code_frame, cached_span));
  }

  // The lookup's wrapper, cloned on the first namespace that gets this far and
  // shared by the rest. A call whose namespaces all hit the cache above never
  // builds one at all.
  let wrapped_call = lookup.wrapped(&AstBuilder::new(state.allocator()));

  let source_file = memoize_module(wrapped_call, wrapped_call, state, &file_name)?;

  // One index over the whole module, not one walk per namespace key: the debug
  // path asks this question once per style, and the walk it replaces made a
  // `dev` build quadratic in the size of a file that is one long list of them.
  let span = match state.key_span_index() {
    Some(index) => index.resolve(&query),
    None => return Err(no_module_to_quote(state)),
  };

  state
    .diagnostic_memo_mut()
    .insert_cached_span(cache_key, span);

  Ok((CodeFrame::new(source_file), span))
}

/// The per-namespace half of a key-span cache key, mixed with the call digest
/// from [`CallLookup::digest`]. 128 bits for the same reason as
/// [`compute_cache_key`].
///
/// Hashed as one tuple rather than field by field, so the wide hasher is built
/// once and the pieces cannot drift out of the key by being added to the
/// function and forgotten in the digest.
fn compute_key_span_cache_key(siblings_digest: u128, query: &NamespaceKeyQuery) -> u128 {
  stable_hash_wide(&(
    "stylex-key-span:v5",
    siblings_digest,
    query.namespace_key,
    // `SmallVec` hashes as a slice, exactly as a `Vec` would, over the same
    // names in the same order.
    sorted_value_keys(query.namespace_value_keys.iter()),
    query.target_offset,
  ))
}

/// How many value keys are ordered on the stack before the sort falls back to
/// the heap.
///
/// One namespace's value is a handful of CSS properties, so this covers what a
/// style object holds while the buffer stays small enough for a function the
/// debug path calls once per namespace of every call.
const INLINE_VALUE_KEYS: usize = 16;

/// `keys` in the one order the cache key may hash them in.
///
/// Sorted, because the keys arrive from a hash set whose iteration order is not
/// part of the identity being keyed. Two namespaces spelling the same
/// properties are the same namespace. Two things keep the ordering off the
/// heap, and both are load-bearing. The buffer is inline up to
/// [`INLINE_VALUE_KEYS`], and the sort is the unstable one, because the stable
/// sort allocates scratch space of its own. Equal elements cannot be told apart
/// here anyway. They come from a set, so there are none.
fn sorted_value_keys<'keys>(
  keys: impl Iterator<Item = &'keys Atom>,
) -> SmallVec<[&'keys Atom; INLINE_VALUE_KEYS]> {
  let mut sorted: SmallVec<[&'keys Atom; INLINE_VALUE_KEYS]> = keys.collect();
  sorted.sort_unstable();

  sorted
}

/// Loads a CodeFrame for a cached answer: the state's memoized text when it has
/// one, else the file on disk.
fn load_code_frame_from_cache_for_state<'a>(
  file_name: &FileName,
  state: &impl DiagnosticState<'a>,
) -> Result<CodeFrame, Error> {
  let source_file = match state.get_seen_module_source_code() {
    // The memoized file is reused, not rebuilt: the debug-data path calls this
    // once per style.
    Some((_, Some(source_code))) => source_file_for_text(file_name, source_code),
    _ => SourceFile::new(
      file_name.clone(),
      read_source_file(file_name)
        .map_err(|error| anyhow::anyhow!("Failed to read source file: {}", error))?,
    ),
  };

  Ok(CodeFrame::new(source_file))
}

/// Finds the span of a target expression within a program AST
fn find_expression_span<'a>(
  allocator: &'a Allocator,
  module: &Program<'a>,
  target_expression: &Expression<'a>,
) -> Span {
  let mut finder = ExpressionFinder::new(allocator, target_expression);
  finder.visit_program(module);

  if let Some(span) = finder.get_span() {
    return span;
  }

  // Fallback: try finding after template literal conversion
  let mut converted_target = target_expression.clone_keep(allocator);
  TplConverter::new(allocator).visit_expression(&mut converted_target);
  let mut fallback_finder = ExpressionFinder::new(allocator, &converted_target);
  fallback_finder.visit_program(module);

  // The target expression's own span belongs to the compiled file, not the
  // text the frame quotes, so its offsets are meaningless here and can even
  // land inside a multi-byte character. A dummy span signals "location
  // unknown" instead.
  fallback_finder.get_span().unwrap_or(DUMMY_SP)
}

/// Runs `visit` against the module's parsed, normalized source, parsing and
/// memoizing it first if that has not happened yet. Returns the source file the
/// module was parsed from with what `visit` answered.
fn with_memoized_module<'a, T>(
  wrapped_expression: &Expression<'a>,
  target_expression: &Expression<'a>,
  state: &mut impl DiagnosticState<'a>,
  file_name: &FileName,
  visit: impl FnOnce(&'a Program<'a>) -> T,
) -> Result<(Arc<SourceFile>, T), Error> {
  let source_file = memoize_module(wrapped_expression, target_expression, state, file_name)?;

  match state.get_seen_module_source_code() {
    Some((module, _)) => Ok((source_file, visit(module))),
    None => Err(no_module_to_quote(state)),
  }
}

/// The answer when the frame has no module to quote, named by the file it was
/// looking for.
///
/// Raised where no candidate text parsed, and again where a memoized module is
/// asked for after [`memoize_module`] returned `Ok`. That second case is not
/// reachable in practice, since the call either found a memoized module or
/// stored one. It stays an error rather than a panic, because the getters' types
/// cannot say so and a diagnostic aid must never be the reason a build stops.
fn no_module_to_quote<'a>(state: &impl DiagnosticState<'a>) -> Error {
  anyhow::anyhow!("Failed to parse source file: {}", state.get_filename())
}

/// Parses and memoizes the module's own source on the state, unless a previous
/// lookup already did. Returns the source file the memoized module was parsed
/// from, which is the text a frame quotes.
///
/// Separate from [`with_memoized_module`] because the namespace-key lookup does
/// not want the module itself: it wants the key span index built from it, which
/// the state hands out and which cannot be borrowed out of a closure holding the
/// module.
fn memoize_module<'a>(
  wrapped_expression: &Expression<'a>,
  target_expression: &Expression<'a>,
  state: &mut impl DiagnosticState<'a>,
  file_name: &FileName,
) -> Result<Arc<SourceFile>, Error> {
  if let Some((_, Some(source_code))) = state.get_seen_module_source_code() {
    return Ok(source_file_for_text(file_name, source_code));
  }

  let mut authored_text_found = false;

  for candidate in source_code_candidates(state) {
    // Made here rather than in the list, so a text that a better candidate
    // makes unnecessary is never built. Printing the memoized module walks all
    // of it, which a file read before it usually makes unnecessary.
    let Some(source_code) = candidate.source_code(state, file_name) else {
      continue;
    };

    authored_text_found = true;

    if let Some(source_file) = try_memoize_source(source_code, target_expression, state, file_name)
    {
      return Ok(source_file);
    }
  }

  if authored_text_found {
    return Err(no_module_to_quote(state));
  }

  // No authored text can be read, so the frame quotes a module made of the
  // expression alone. Such a module always parses, which is what keeps an
  // answer available. The outcome is not examined for that reason: a state that
  // kept nothing is reported by the caller that asks for the module back.
  let b = AstBuilder::new(state.allocator());
  let synthesized = print_module(&create_module(&b, wrapped_expression), PrintStyle::Default);
  let source_file = SourceFile::new(file_name.clone(), synthesized);

  let _ = try_memoize_file(&source_file, target_expression, state);

  Ok(source_file)
}

/// Parses `source_code` and memoizes the module on `state` with its source
/// file. `None` when the text does not parse, so the caller can go on to the
/// next candidate.
fn try_memoize_source<'a>(
  source_code: String,
  target_expression: &Expression<'a>,
  state: &mut impl DiagnosticState<'a>,
  file_name: &FileName,
) -> Option<Arc<SourceFile>> {
  let source_file = SourceFile::new(file_name.clone(), source_code);

  try_memoize_file(&source_file, target_expression, state).then_some(source_file)
}

/// [`try_memoize_source`] for a source file already made.
fn try_memoize_file<'a>(
  source_file: &Arc<SourceFile>,
  target_expression: &Expression<'a>,
  state: &mut impl DiagnosticState<'a>,
) -> bool {
  let allocator = state.allocator();
  let Some(program) = parse_and_normalize_program(
    allocator,
    source_file,
    state.get_filename(),
    target_expression,
  ) else {
    return false;
  };

  // The state keeps the file the frame quotes, so the text it hands back later
  // is that same allocation and not a copy of it.
  state.set_seen_module_source_code(allocator.alloc(program), Some(source_file.clone()));
  remember_source_file(source_file);

  true
}

/// Where the text of the module the frame quotes may come from.
enum SourceCandidate {
  /// The file on disk, as `useRealFileForSource` permits.
  Disk,
  /// The text the compiler was given for the file.
  Given,
  /// The memoized module, printed back out from its AST.
  PrintedModule,
}

impl SourceCandidate {
  /// The text, or `None` where this source cannot supply one: a file that is
  /// not there, or a name no file can be read from.
  fn source_code<'a>(
    &self,
    state: &impl DiagnosticState<'a>,
    file_name: &FileName,
  ) -> Option<String> {
    match self {
      Self::Disk => read_source_file(file_name).ok(),
      Self::Given => state.input_source_text().map(str::to_owned),
      Self::PrintedModule => {
        let (module, _) = state.get_seen_module_source_code()?;

        Some(print_module(module, PrintStyle::Readable))
      },
    }
  }
}

/// The sources the module the frame quotes may come from, best first.
///
/// While `useRealFileForSource` is on, the file on disk comes first and the
/// text the compiler was given is the fallback for a file that is not there.
/// Both keep the authored layout, which is the only one a `file:line` may be
/// measured against. When the option is off, no file is opened and a module
/// memoized without its text is printed back out, as the option documents.
///
/// A list rather than one source because `filename` can name a host file whose
/// content is not the JavaScript the compiler was fed: a single-file component,
/// an `.mdx`, a `?query`-suffixed name that still resolves on disk, or a file
/// edited since the read. [`memoize_module`] takes the first candidate that
/// parses, so such a file degrades to the text the compiler holds instead of
/// leaving the diagnostic with no frame. Where no candidate supplies a text at
/// all, that caller synthesizes a module from the expression itself, which is
/// how an answer stays available.
///
/// The memoized *text* is not a candidate here: the only caller reaches this
/// after finding there is none.
fn source_code_candidates<'a>(state: &impl DiagnosticState<'a>) -> SmallVec<[SourceCandidate; 3]> {
  let mut candidates = SmallVec::new();

  if state.reads_source_from_disk() {
    candidates.push(SourceCandidate::Disk);
    candidates.push(SourceCandidate::Given);
  }

  // A module printed back out from its AST lays its lines out differently from
  // the authored file, so it is quoted only after every authored text.
  candidates.push(SourceCandidate::PrintedModule);

  candidates
}

/// Parses `source_file` with oxc into `allocator` and normalizes it: types
/// stripped, template literals converted. The grammar is the one the compiler
/// reads `filename` with, so a module that parsed there parses here: a `.ts`
/// module holding a generic arrow is read as TypeScript without JSX by both,
/// and its refusal keeps its frame.
fn parse_and_normalize_program<'a>(
  allocator: &'a Allocator,
  source_file: &SourceFile,
  filename: &str,
  target_expression: &Expression<'_>,
) -> Option<Program<'a>> {
  let text = allocator.alloc_str(&source_file.src);
  let source_type: SourceType = source_type_for_file(Path::new(filename));
  let parsed = Parser::new(allocator, text, source_type).parse();

  if parsed.fatal_error || parsed.diagnostics.has_errors() {
    let error = match parsed.diagnostics.errors().next() {
      Some(diagnostic) => anyhow::anyhow!("{}", diagnostic),
      None => anyhow::anyhow!("Syntax Error"),
    };
    warn_unparseable(&error, filename, target_expression);
    return None;
  }

  let mut program = parsed.program;
  StripTypes::new(allocator).visit_program(&mut program);
  TplConverter::new(allocator).visit_program(&mut program);

  Some(program)
}

/// Reports that the module's own source could not be parsed, so nothing can be
/// searched for a position. Same split as [`warn_no_code_frame`].
fn warn_unparseable(error: &Error, filename: &str, target: &Expression<'_>) {
  if log::log_enabled!(log::Level::Debug) {
    debug!(
      "Failed to parse program: {:?}. File: {}. Expression: {:?}",
      error, filename, target
    );
  } else {
    warn!("Failed to parse program: {:?}. File: {}", error, filename);
  }
}

/// Prints `module` through the installed front end when there is one, else
/// with `oxc_codegen`. Empty when nothing can print it: the callers print only
/// to quote or serialize.
pub fn print_module(module: &Program<'_>, style: PrintStyle) -> String {
  printed_or_empty(front_end::print_program(module, style))
}

/// What a print leaves behind: its code, or no code when it failed. The caller
/// is printing only to *quote* a module back, so an empty quote is the graceful
/// answer.
fn printed_or_empty(printed: Result<String, String>) -> String {
  printed.unwrap_or_else(|message| {
    warn!("Failed to print a module: {}", message);
    String::new()
  })
}

/// A module of one expression statement holding a clone of `wrapped_expression`,
/// contexts kept.
pub fn create_module<'a>(b: &AstBuilder<'a>, wrapped_expression: &Expression<'a>) -> Program<'a> {
  let mut body = ArenaVec::with_capacity_in(1, b);
  body.push(Statement::new_expression_statement(
    DUMMY_SP,
    wrapped_expression.clone_keep(b.allocator()),
    b,
  ));

  Program::new(
    DUMMY_SP,
    SourceType::tsx(),
    "",
    ArenaVec::new_in(b),
    None,
    ArenaVec::new_in(b),
    body,
    b,
  )
}

/// Visitor that searches for a specific expression in an AST.
/// Uses discriminant matching for fast filtering before the structural
/// comparison.
///
/// The comparison is oxc's `ContentEq`, which ignores spans and the semantic
/// id cells contexts live in, as SWC's `eq_ignore_span` over a target with its
/// contexts emptied did. Like SWC's, it compares a string literal by its value
/// and a number by its value, not by their raw text.
pub(crate) struct ExpressionFinder<'a> {
  target: Expression<'a>,
  target_discriminant: std::mem::Discriminant<Expression<'a>>,
  found_span: Option<Span>,
}

/// Removes the type annotations of binding identifiers, as SWC's `Cleaner` did, and the
/// optional mark SWC's identifier equality ignored.
/// oxc holds them on the node that owns the binding, so only an annotation of a
/// plain identifier pattern is removed: SWC kept the ones of destructuring and
/// rest patterns.
struct Cleaner;

impl<'a> VisitMut<'a> for Cleaner {
  fn visit_formal_parameter(&mut self, param: &mut FormalParameter<'a>) {
    if matches!(param.pattern, BindingPattern::BindingIdentifier(_)) {
      param.type_annotation = None;
      // SWC's identifier equality ignored `optional`, so `x?` matches `x`.
      param.optional = false;
    }
    walk_mut::walk_formal_parameter(self, param);
  }

  fn visit_variable_declarator(&mut self, declarator: &mut VariableDeclarator<'a>) {
    if matches!(declarator.id, BindingPattern::BindingIdentifier(_)) {
      declarator.type_annotation = None;
    }
    walk_mut::walk_variable_declarator(self, declarator);
  }

  fn visit_catch_parameter(&mut self, param: &mut CatchParameter<'a>) {
    if matches!(param.pattern, BindingPattern::BindingIdentifier(_)) {
      param.type_annotation = None;
    }
    walk_mut::walk_catch_parameter(self, param);
  }

  fn visit_ts_type(&mut self, _: &mut TSType<'a>) {}
}

impl<'a> ExpressionFinder<'a> {
  pub(crate) fn new(allocator: &'a Allocator, target: &Expression<'a>) -> Self {
    let mut cleaned_target = target.clone_keep(allocator);
    walk_mut::walk_expression(&mut Cleaner, &mut cleaned_target);
    let target_discriminant = std::mem::discriminant(&cleaned_target);

    Self {
      target: cleaned_target,
      target_discriminant,
      found_span: None,
    }
  }

  pub(crate) fn get_span(&self) -> Option<Span> {
    self.found_span
  }
}

/// Visitor that normalizes template literals and string concatenations.
/// Helps match expressions that may be written differently in source vs AST.
pub(crate) struct TplConverter<'a> {
  allocator: &'a Allocator,
}

impl<'a> TplConverter<'a> {
  pub(crate) fn new(allocator: &'a Allocator) -> Self {
    Self { allocator }
  }
}

impl<'a> VisitMut<'a> for TplConverter<'a> {
  fn visit_expression(&mut self, expr: &mut Expression<'a>) {
    let b = &AstBuilder::new(self.allocator);
    let taken = expr.take_in(b);
    *expr = convert_simple_tpl_to_str_expr(b, convert_concat_to_tpl_expr(b, taken));
    walk_mut::walk_expression(self, expr);
  }

  fn visit_ts_type(&mut self, _: &mut TSType<'a>) {}
}

impl<'a> Visit<'a> for ExpressionFinder<'a> {
  fn visit_expression(&mut self, expr: &Expression<'a>) {
    if self.found_span.is_some() {
      return;
    }

    // Fast discriminant check filters expressions by variant type
    if std::mem::discriminant(expr) != self.target_discriminant {
      let chain_matches = match (&self.target, expr) {
        (Expression::ChainExpression(chain), link) => chain_link_matches(&chain.expression, link),
        (link, Expression::ChainExpression(chain)) => chain_link_matches(&chain.expression, link),
        _ => false,
      };
      if chain_matches {
        self.found_span = Some(expr.span());
        return;
      }
      walk::walk_expression(self, expr);
      return;
    }

    // Expensive structural comparison only for matching variants
    if self.target.content_eq(expr) {
      self.found_span = Some(expr.span());
      return;
    }

    walk::walk_expression(self, expr);
  }

  // SWC held an update's operand as an expression; oxc holds it as an assignment target.
  fn visit_update_expression(&mut self, update: &UpdateExpression<'a>) {
    if self.found_span.is_some() {
      return;
    }

    if assignment_target_matches(&self.target, &update.argument) {
      self.found_span = Some(update.argument.span());
      return;
    }

    walk::walk_update_expression(self, update);
  }

  // A key that is not computed was no expression in SWC (`PropName`), so it is not searched.
  // Nor is a shorthand property's value: SWC held `{ c }` as a plain identifier.
  fn visit_object_property(&mut self, property: &ObjectProperty<'a>) {
    if property.shorthand {
      return;
    }
    if property.computed {
      self.visit_property_key(&property.key);
    }
    self.visit_expression(&property.value);
  }

  fn visit_method_definition(&mut self, method: &MethodDefinition<'a>) {
    self.visit_decorators(&method.decorators);
    if method.computed {
      self.visit_property_key(&method.key);
    }
    self.visit_function(&method.value, method.kind.scope_flags());
  }

  fn visit_property_definition(&mut self, property: &PropertyDefinition<'a>) {
    self.visit_decorators(&property.decorators);
    if property.computed {
      self.visit_property_key(&property.key);
    }
    if let Some(value) = &property.value {
      self.visit_expression(value);
    }
  }

  fn visit_accessor_property(&mut self, accessor: &AccessorProperty<'a>) {
    self.visit_decorators(&accessor.decorators);
    if accessor.computed {
      self.visit_property_key(&accessor.key);
    }
    if let Some(value) = &accessor.value {
      self.visit_expression(value);
    }
  }

  fn visit_binding_property(&mut self, property: &BindingProperty<'a>) {
    if property.computed {
      self.visit_property_key(&property.key);
    }
    self.visit_binding_pattern(&property.value);
  }

  fn visit_assignment_target_property_property(
    &mut self,
    property: &AssignmentTargetPropertyProperty<'a>,
  ) {
    if property.computed {
      self.visit_property_key(&property.name);
    }
    self.visit_assignment_target_maybe_default(&property.binding);
  }

  // What SWC's `noop_visit_type!` skipped.
  fn visit_ts_type(&mut self, _: &TSType<'a>) {}
  fn visit_ts_type_annotation(&mut self, _: &TSTypeAnnotation<'a>) {}
  fn visit_ts_type_parameter_declaration(&mut self, _: &TSTypeParameterDeclaration<'a>) {}
  fn visit_ts_type_parameter_instantiation(&mut self, _: &TSTypeParameterInstantiation<'a>) {}
  fn visit_ts_type_alias_declaration(&mut self, _: &TSTypeAliasDeclaration<'a>) {}
  fn visit_ts_interface_declaration(&mut self, _: &TSInterfaceDeclaration<'a>) {}
  fn visit_ts_index_signature(&mut self, _: &TSIndexSignature<'a>) {}
  fn visit_ts_class_implements(&mut self, _: &TSClassImplements<'a>) {}
}

/// Whether the chain element `target` equals `link`, a member or call inside a longer chain.
///
/// SWC held every link of an optional chain as a chain node of its own, so `a?.b` in
/// `a?.b.c` and a whole chain `a?.b` matched each other. oxc holds one chain node around the
/// whole chain, and its inner links are plain members and calls. A link with no `?.` in it
/// never equals a chain's element, which always holds one.
fn chain_link_matches<'a>(target: &ChainElement<'a>, link: &Expression<'a>) -> bool {
  match (target, link) {
    (ChainElement::CallExpression(target), Expression::CallExpression(link)) => {
      target.content_eq(link)
    },
    (ChainElement::StaticMemberExpression(target), Expression::StaticMemberExpression(link)) => {
      target.content_eq(link)
    },
    (
      ChainElement::ComputedMemberExpression(target),
      Expression::ComputedMemberExpression(link),
    ) => target.content_eq(link),
    (ChainElement::PrivateFieldExpression(target), Expression::PrivateFieldExpression(link)) => {
      target.content_eq(link)
    },
    _ => false,
  }
}

/// Whether `target` equals the update operand `operand`, as SWC compared the operand
/// expression: an identifier or a member expression.
fn assignment_target_matches<'a>(
  target: &Expression<'a>,
  operand: &SimpleAssignmentTarget<'a>,
) -> bool {
  match (target, operand) {
    (
      Expression::Identifier(target),
      SimpleAssignmentTarget::AssignmentTargetIdentifier(operand),
    ) => target.content_eq(operand),
    (
      Expression::StaticMemberExpression(target),
      SimpleAssignmentTarget::StaticMemberExpression(operand),
    ) => target.content_eq(operand),
    (
      Expression::ComputedMemberExpression(target),
      SimpleAssignmentTarget::ComputedMemberExpression(operand),
    ) => target.content_eq(operand),
    (
      Expression::PrivateFieldExpression(target),
      SimpleAssignmentTarget::PrivateFieldExpression(operand),
    ) => target.content_eq(operand),
    _ => false,
  }
}

#[track_caller]
#[cold]
pub fn build_code_frame_error_and_panic<'a>(
  wrapped_expression: &Expression<'a>,
  fault_expression: &Expression<'a>,
  error_message: &str,
  state: &mut impl DiagnosticState<'a>,
) -> ! {
  let caller_location = std::panic::Location::caller();
  record_fault(fault_expression, state);
  capture_error_frame(wrapped_expression, fault_expression, error_message, state);

  // A host that catches the error renders its own code frame from the
  // recorded span; nothing is printed to stderr then.
  let quiet = stylex_macros::stylex_error::is_panic_stderr_suppressed();
  let located = if quiet {
    // The host frames the error itself; the re-read and re-parse below only
    // serve the printed frame and its line.
    Err(anyhow::anyhow!("code frame left to the host"))
  } else {
    get_span_from_source_code(wrapped_expression, fault_expression, state)
  };
  let (file, line) = match located {
    Ok((code_frame, span)) => {
      if !quiet {
        code_frame.emit_error(span, error_message);
      }
      let line_num = code_frame.try_get_span_line_number(span);
      (Some(state.get_filename().to_owned()), line_num)
    },
    Err(error) => {
      if !quiet {
        warn_no_code_frame(&error, state.get_filename(), fault_expression);
      }
      (Some(state.get_filename().to_owned()), None)
    },
  };

  let err = StyleXError {
    message: error_message.to_string().into(),
    file: file.map(Into::into),
    key_path: None,
    line,
    col: None,
    source_location: Some(format!("{}:{}", caller_location.file(), caller_location.line()).into()),
  };

  __stylex_panic(err)
}

/// Like [`build_code_frame_error_and_panic_at`], but the error is reported at
/// `reported` (the node the Babel plugin throws at, e.g. the variable
/// declarator of a top-level call) rather than at `expr`. `reported` is an oxc
/// span of the compiled file.
#[track_caller]
#[cold]
pub fn build_code_frame_error_and_panic_reported_at<'a>(
  expr: &Expression<'a>,
  reported: Span,
  error_message: &str,
  state: &mut impl DiagnosticState<'a>,
) -> ! {
  let outcome = std::panic::catch_unwind(AssertUnwindSafe(|| {
    build_code_frame_error_and_panic(expr, expr, error_message, state)
  }));
  let Err(payload) = outcome;
  if !is_dummy(reported) {
    // The caller names the node the error is about; a binding the fault
    // expression's refusal framed is not it.
    stylex_macros::stylex_error::report_panic_at(reported.start, reported.end);
  }
  std::panic::resume_unwind(payload)
}

#[track_caller]
#[cold]
pub fn build_code_frame_error_and_panic_at<'a>(
  expr: &Expression<'a>,
  error_message: &str,
  state: &mut impl DiagnosticState<'a>,
) -> ! {
  build_code_frame_error_and_panic(expr, expr, error_message, state)
}

#[cfg(test)]
#[path = "tests/code_frame_test.rs"]
mod tests;
