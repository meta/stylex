#[path = "evaluation_scope.rs"]
pub mod evaluation_scope;
pub use evaluation_scope::EvaluationHeap;
use rustc_hash::{FxHashMap, FxHashSet};
use std::cell::OnceCell;
use std::{borrow::Cow, env, option::Option, path::Path, rc::Rc, sync::Arc};
use stylex_macros::stylex_panic;

use log::{debug, warn};
use stylex_oxc_ast::{
  AstBuilder, Atom, CtxtGen, DUMMY_SP, FileName, Id, IdentLike, SourceFile, alloc_keep,
  allocator::{Allocator, Box as ArenaBox, GetAllocator, Vec as ArenaVec},
  ast::{
    ArrowFunctionExpression, BindingIdentifier, BindingPattern, CallExpression as CallExpr,
    ExportNamedDeclaration, Expression as Expr, Function, IdentifierReference,
    ImportDeclaration as ImportDecl, ImportDeclarationSpecifier as ImportSpecifier,
    ImportOrExportKind, JSXAttributeItem, MemberExpression as MemberExpr, ModuleExportName,
    ObjectProperty, Program, Statement, TSModuleBlock, VariableDeclarationKind,
    VariableDeclarator as VarDeclarator,
  },
  clone_keep,
  ctxt::is_dummy,
  span::{ContentEq, GetSpan, Span},
  str::Ident,
  syntax::scope::ScopeFlags,
  visit::{Visit, walk},
};
use stylex_path_resolver::{
  package_json::{
    PackageJsonExtended, find_closest_package_json_folder, get_package_json_name,
    package_json_name_at,
  },
  resolvers::{EXTENSIONS, resolve_file_path},
  utils::relative_path,
};
use stylex_utils::collections::{FxIndexMap as IndexMap, FxIndexSet as IndexSet};

use crate::call_positions::{CallPositions, Position};
use crate::flat_compiled_styles_value::FlatCompiledStylesValue;
use crate::types::{FlatCompiledStyles, InjectableStylesMap};
use stylex_ast::ast::convertors::{
  create_js_number_expr, create_number_expr, create_string_expr, init_call, normalize_expr,
};
use stylex_ast::ast::factories::{
  create_call_expr, create_expr_or_spread, create_key_value_prop, create_object_expression,
  create_string_key_value_prop,
};
use stylex_ast::ast::imports::local_binding_of;
use stylex_ast::ast::source_file::{
  extract_filename_from_path, extract_filename_with_ext_from_path, extract_path,
};
use stylex_constants::constants::{
  api_names::{
    STYLEX_ATTRS, STYLEX_CREATE, STYLEX_CREATE_THEME, STYLEX_DEFAULT_MARKER, STYLEX_DEFINE_CONSTS,
    STYLEX_DEFINE_MARKER, STYLEX_DEFINE_VARS, STYLEX_ENV, STYLEX_FIRST_THAT_WORKS,
    STYLEX_KEYFRAMES, STYLEX_POSITION_TRY, STYLEX_PROPS, STYLEX_TYPES, STYLEX_UNSTABLE_CONDITIONAL,
    STYLEX_UNSTABLE_CREATE_THEME_NESTED, STYLEX_UNSTABLE_DEFINE_CONSTS_NESTED,
    STYLEX_UNSTABLE_DEFINE_VARS_NESTED, STYLEX_VIEW_TRANSITION_CLASS, STYLEX_WHEN,
  },
  common::{CONSTS_FILE_EXTENSION, DEFAULT_INJECT_PATH},
};
use stylex_diagnostics::{memo::DiagnosticMemo, state::DiagnosticState};
use stylex_enums::{
  core::TransformationCycle, declaration_type::DeclarationType,
  import_path_resolution::ImportPathResolution,
};
use stylex_state_index::{
  candidate_index::CandidateIndex,
  key_span_index::{KeySpanIndex, ModuleBase},
};
use stylex_structures::{
  style_vars_to_keep::StyleVarsToKeep, top_level_expression::TopLevelExpression,
};
use stylex_utils::{
  hash::{
    stable_hash_unspanned, stable_hash_unspanned_call, stable_hash_unspanned_declarator,
    stable_hash_unspanned_declarator_with_init, stable_hash_unspanned_member,
  },
  node_kind::get_expr_node_kind,
};

use crate::{
  functions::{FunctionMap, RuleCallFunctionMaps, RuleCallHelpers},
  seen_value::{SeenKey, SeenValue},
  types::{InjectImportIdents, SeenModuleSource, StylesObjectMap},
};
use stylex_structures::{
  evaluation_depth::MAX_EVALUATION_DEPTH,
  fold_ceilings::{MAX_FOLDED_CHARACTERS, MAX_FOLDED_ENTRIES},
  named_import_source::{ImportSources, NamedImportSource, RuntimeInjectionState},
  plugin_pass::PluginPass,
  stylex_options::{CheckModuleResolution, StyleXOptions},
  stylex_state_options::StyleXStateOptions,
};
use stylex_types::structures::meta_data::MetaData;

// SWC visitors are sequential per file; cross-file parallelism is provided by the host (Node worker pool calls into the NAPI binding from multiple threads, each with its own StateManager).
const TRANSFORMED_VARS_FILE_EXTENSION: &str = ".transformed";

fn babel_uid_hint(hint: &str) -> String {
  let normalized = hint
    .chars()
    .map(|character| {
      if is_valid_continue(character) || matches!(character, '\u{200c}' | '\u{200d}') {
        character
      } else {
        '-'
      }
    })
    .collect::<String>();
  let mut value = String::new();
  let mut capitalize = false;
  for character in normalized
    .chars()
    .skip_while(|c| *c == '-' || c.is_ascii_digit())
  {
    if character == '-' || character.is_whitespace() {
      capitalize = true;
      continue;
    }
    if capitalize {
      value.extend(character.to_uppercase());
      capitalize = false;
    } else {
      value.push(character);
    }
  }
  value
    .trim_start_matches('_')
    .trim_end_matches(|c: char| c.is_ascii_digit())
    .to_owned()
}

/// SWC's `Ident::is_valid_continue`: `$`, `_`, ASCII letters and digits, and Unicode `ID_Continue`.
fn is_valid_continue(character: char) -> bool {
  match character.is_ascii() {
    true => character == '$' || character == '_' || character.is_ascii_alphanumeric(),
    false => unicode_id_start::is_id_continue_unicode(character),
  }
}

/// SWC's `Ident::eq_ignore_span` for two calls: the same call with the same contexts.
fn call_eq_ignore_span(left: &CallExpr<'_>, right: &CallExpr<'_>) -> bool {
  stable_hash_unspanned_call(left) == stable_hash_unspanned_call(right)
}

/// A copy of `declarator` (contexts kept) initialised by `init`: what cloning the whole
/// declarator and then replacing its initializer gives, without copying the initializer it drops.
fn with_init<'a>(
  declarator: &VarDeclarator<'a>,
  init: Expr<'a>,
  allocator: &'a Allocator,
) -> VarDeclarator<'a> {
  let rewritten = VarDeclarator::new(
    declarator.span,
    clone_keep(&declarator.id, allocator),
    clone_keep(&declarator.type_annotation, allocator),
    Some(init),
    declarator.definite,
    &AstBuilder::new(allocator),
  );
  rewritten
    .node_id
    .set(clone_keep(&declarator.node_id, allocator).get());
  rewritten
}

/// Whether a call the call indexes hold under `call`'s key reads as `call`.
///
/// Every candidate is recorded under its own call's `stable_hash_unspanned_call`, the indexes are
/// asked with `call`'s, and recorded nodes are immutable arena clones whose keys never change. So a
/// candidate's key equals `call`'s, which is what `call_eq_ignore_span` compares: the answer is
/// yes without hashing either call again. Debug builds hash both and check.
#[inline]
fn indexed_call_reads_as(recorded: &CallExpr<'_>, call: &CallExpr<'_>) -> bool {
  debug_assert!(
    call_eq_ignore_span(recorded, call),
    "a call index holds a call under a key it does not hash to"
  );
  let _ = (recorded, call);
  true
}

/// The keys [`StateManager::holds_declaration`] compares, per recorded declarator.
#[derive(Clone, Debug, Default)]
struct DeclarationKeys {
  /// The initializer's `stable_hash_unspanned_call` when the initializer is itself a call, which
  /// is its `stable_hash_unspanned` too.
  direct_call_init: Option<u128>,
  declarator: OnceCell<u128>,
  /// The address of the program's declarator the recorded one was copied from.
  origin: Option<usize>,
}

impl DeclarationKeys {
  fn new(declarator: &VarDeclarator<'_>, init_call_key: Option<u128>) -> Self {
    Self {
      direct_call_init: init_call_key
        .filter(|_| matches!(declarator.init, Some(Expr::CallExpression(_)))),
      declarator: OnceCell::new(),
      origin: None,
    }
  }

  fn declarator_key(&self, recorded: &VarDeclarator<'_>) -> u128 {
    *self.declarator.get_or_init(|| match self.direct_call_init {
      Some(init) => stable_hash_unspanned_declarator_with_init(recorded, Some(init)),
      None => stable_hash_unspanned_declarator(recorded),
    })
  }
}

/// SWC's `eq_ignore_span` for two expressions.
fn expr_eq_ignore_span(left: &Expr<'_>, right: &Expr<'_>) -> bool {
  stable_hash_unspanned(left) == stable_hash_unspanned(right)
}

/// SWC's `eq_ignore_span` for two member expressions.
fn member_eq_ignore_span(left: &MemberExpr<'_>, right: &MemberExpr<'_>) -> bool {
  stable_hash_unspanned_member(left) == stable_hash_unspanned_member(right)
}

/// SWC's `eq_ignore_span` for two declarators.
fn declarator_eq_ignore_span(left: &VarDeclarator<'_>, right: &VarDeclarator<'_>) -> bool {
  stable_hash_unspanned_declarator(left) == stable_hash_unspanned_declarator(right)
}

/// SWC's `Pat::as_ident` for a declarator's pattern.
fn binding_of<'b, 'a>(declarator: &'b VarDeclarator<'a>) -> Option<&'b BindingIdentifier<'a>> {
  match &declarator.id {
    BindingPattern::BindingIdentifier(binding) => Some(binding),
    _ => None,
  }
}

/// The source of an import as a string, when it has a UTF-8 form.
fn import_source<'b>(import: &'b ImportDecl<'_>) -> Option<&'b str> {
  import.source.value.as_str()
}

/// Whether an import is `import type`.
fn is_type_only(import: &ImportDecl<'_>) -> bool {
  import.import_kind == ImportOrExportKind::Type
}

type AtomHashSet = FxHashSet<Atom>;

/// SWC's `NamedExport`: `export { … }`, with or without a source. oxc has one node for each.
#[derive(Clone, Copy, Debug)]
pub enum NamedExport<'a> {
  /// `export { a, b as c }`.
  Local(&'a ExportNamedDeclaration<'a>),
  /// `export { a } from 'source'`.
  From(&'a stylex_oxc_ast::ast::ExportFromDeclaration<'a>),
}

impl<'a> NamedExport<'a> {
  /// The specifiers, in source order.
  pub fn specifiers(&self) -> &'a [stylex_oxc_ast::ast::ExportSpecifier<'a>] {
    match self {
      Self::Local(export) => &export.specifiers,
      Self::From(export) => &export.specifiers,
    }
  }

  /// SWC's `src.is_some()`.
  pub fn has_source(&self) -> bool {
    matches!(self, Self::From(_))
  }
}

/// One builder per file, shared by every clone of the state so node ids never repeat.
#[derive(Clone)]
struct SharedBuilder<'a>(Rc<AstBuilder<'a>>);

impl std::fmt::Debug for SharedBuilder<'_> {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.write_str("AstBuilder")
  }
}

#[cfg(test)]
#[path = "current_public_imports.rs"]
mod current_public_imports;

/// Stable identifier for a top-level declarator.
pub type DeclId<'a> = Id<'a>;

/// Position in the final emitted module body where a [`PendingInsertion`] item should land.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InsertionSlot {
  /// Value-level namespace imports injected so an `sx` attribute can reference the `stylex` runtime (`import * as stylex from '...'`).
  PrependImport,
  /// Runtime injection helpers (`import _inject` + `var _inject2`).
  BeforeImports,
  /// Theme side-effect imports added by `treeshake_compensation`.
  ThemeImports,
  /// A confident read keeps the exact declaration whose binding was evaluated.
  ThemeImportAt(Span),
  /// Hoisted dynamic-style constants.
  AfterImports,
  /// A generated item that belongs immediately before this original statement.
  BeforeStatement(Span),
  /// An existing import receives the generated specifiers without changing its source token.
  AugmentImport(Span),
  /// An injection alias follows the import selected by Babel's helper.
  AfterStatement(Span),
  /// Per-statement style metadata (the `_inject2(...)` calls) keyed by the stable hash of the object the call was replaced by.
  BeforeDecl(u128),
}

/// A generated statement waiting for its slot; an arena node owned by no tree until it is
/// spliced in (as a clone).
#[derive(Debug, Clone)]
pub(crate) struct PendingInsertion<'a> {
  pub(crate) slot: InsertionSlot,
  pub(crate) item: &'a Statement<'a>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ImportKind {
  Props,
  Attrs,
  Create,
  FirstThatWorks,
  Keyframes,
  DefineVars,
  DefineVarsNested,
  DefineMarker,
  DefineConsts,
  DefineConstsNested,
  CreateTheme,
  CreateThemeNested,
  Conditional,
  PositionTry,
  ViewTransitionClass,
  DefaultMarker,
  When,
  Types,
  Env,
}

impl ImportKind {
  /// Whether the consuming cycle is the one that transforms a call to this API.
  pub const fn is_read_by_the_consuming_cycle(self) -> bool {
    match self {
      Self::Attrs | Self::Props => true,
      Self::Create
      | Self::FirstThatWorks
      | Self::Keyframes
      | Self::DefineVars
      | Self::DefineVarsNested
      | Self::DefineMarker
      | Self::DefineConsts
      | Self::DefineConstsNested
      | Self::CreateTheme
      | Self::CreateThemeNested
      | Self::Conditional
      | Self::PositionTry
      | Self::ViewTransitionClass
      | Self::DefaultMarker
      | Self::When
      | Self::Types
      | Self::Env => false,
    }
  }

  pub fn from_import_name(name: &str) -> Option<ImportKind> {
    match name {
      STYLEX_CREATE => Some(ImportKind::Create),
      STYLEX_PROPS => Some(ImportKind::Props),
      STYLEX_ATTRS => Some(ImportKind::Attrs),
      STYLEX_KEYFRAMES => Some(ImportKind::Keyframes),
      STYLEX_FIRST_THAT_WORKS => Some(ImportKind::FirstThatWorks),
      STYLEX_DEFINE_VARS => Some(ImportKind::DefineVars),
      STYLEX_UNSTABLE_DEFINE_VARS_NESTED => Some(ImportKind::DefineVarsNested),
      STYLEX_DEFINE_CONSTS => Some(ImportKind::DefineConsts),
      STYLEX_UNSTABLE_DEFINE_CONSTS_NESTED => Some(ImportKind::DefineConstsNested),
      STYLEX_DEFINE_MARKER => Some(ImportKind::DefineMarker),
      STYLEX_CREATE_THEME => Some(ImportKind::CreateTheme),
      STYLEX_UNSTABLE_CREATE_THEME_NESTED => Some(ImportKind::CreateThemeNested),
      STYLEX_UNSTABLE_CONDITIONAL => Some(ImportKind::Conditional),
      STYLEX_POSITION_TRY => Some(ImportKind::PositionTry),
      STYLEX_VIEW_TRANSITION_CLASS => Some(ImportKind::ViewTransitionClass),
      STYLEX_TYPES => Some(ImportKind::Types),
      STYLEX_WHEN => Some(ImportKind::When),
      STYLEX_ENV => Some(ImportKind::Env),
      STYLEX_DEFAULT_MARKER => Some(ImportKind::DefaultMarker),
      _ => None,
    }
  }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ImportState<'a> {
  import_paths: FxHashSet<String>,
  /// Local names bound to a value-level `stylex` namespace/default import, in discovery order.
  stylex_import: IndexSet<ImportSources>,
  stylex_api_imports: FxHashMap<ImportKind, AtomHashSet>,
  namespace_bindings: IndexSet<Id<'a>>,
  api_bindings: FxHashMap<Id<'a>, ImportKind>,
  authored_import_order: Vec<Span>,
}

impl ImportState<'_> {
  fn has_import_paths(&self) -> bool {
    !self.import_paths.is_empty()
  }

  fn insert_import_path(&mut self, source_path: String) {
    self.import_paths.insert(source_path);
  }

  fn insert_stylex_import(&mut self, import_source: ImportSources) {
    self.stylex_import.insert(import_source);
  }

  fn stylex_imports(&self) -> &IndexSet<ImportSources> {
    &self.stylex_import
  }

  fn has_stylex_api_import(&self, kind: ImportKind, sym: &str) -> bool {
    self
      .stylex_api_imports
      .get(&kind)
      .is_some_and(|set| set.contains(sym))
  }

  /// Whether `sym` is bound to a StyleX API that the named cycle transforms.
  fn has_stylex_api_import_for_the_consuming_cycle(&self, sym: &str, consumed: bool) -> bool {
    self
      .stylex_api_imports
      .iter()
      .any(|(kind, set)| kind.is_read_by_the_consuming_cycle() == consumed && set.contains(sym))
  }

  fn insert_stylex_api_import(&mut self, kind: ImportKind, sym: Atom) {
    self.stylex_api_imports.entry(kind).or_default().insert(sym);
  }

  fn get_stylex_api_import(&self, kind: ImportKind) -> Option<&AtomHashSet> {
    self.stylex_api_imports.get(&kind)
  }
}

/// The binding sets one `Discover` pre-scan produced, moved to the state together.
pub struct BindingWrites<'a> {
  /// See [`StateManager::binding_reassignments`].
  pub reassignments: FxHashSet<Id<'a>>,
  /// See [`StateManager::binding_mutations`].
  pub mutations: FxHashSet<Id<'a>>,
  /// See [`StateManager::binding_deep_mutations`].
  pub deep_mutations: FxHashSet<Id<'a>>,
  /// See [`StateManager::declared_bindings`].
  pub declared: FxHashSet<Id<'a>>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ModuleSourceState<'a> {
  seen_module_source_code: Option<Rc<SeenModuleSource<'a>>>,
  /// Where the module being transformed starts, in the compiler's own source map.
  input_module_base: Option<ModuleBase>,
}

impl<'a> ModuleSourceState<'a> {
  /// The memoized module's [`KeySpanIndex`], built on the first lookup that needs it.
  fn key_span_index(&self) -> Option<&KeySpanIndex> {
    let seen_module_source = self.seen_module_source_code.as_deref()?;

    Some(
      seen_module_source
        .key_span_index
        .get_or_init(|| KeySpanIndex::build(seen_module_source.module)),
    )
  }

  fn get_seen_module_source_code(&self) -> Option<(&'a Program<'a>, Option<&str>)> {
    let seen_module_source = self.seen_module_source_code.as_deref()?;

    Some((
      seen_module_source.module,
      seen_module_source
        .source_file
        .as_ref()
        .map(|file| &*file.src),
    ))
  }

  fn set_seen_module_source_code(
    &mut self,
    module: &'a Program<'a>,
    source_file: Option<Arc<SourceFile>>,
  ) {
    self.seen_module_source_code = Some(Rc::new(SeenModuleSource {
      module,
      source_file,

      key_span_index: OnceCell::new(),
    }));
  }
}

#[derive(Clone, Debug)]
struct CalleeMemberSites<'a> {
  /// An arena clone owned by no tree.
  member: &'a MemberExpr<'a>,
  sites: FxHashMap<Span, u32>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct CallExpressionState<'a> {
  #[cfg(test)]
  member_hash_queries: std::cell::Cell<usize>,
  /// The callee member of each registered call, an arena clone (SWC kept the whole callee; only
  /// its member was ever read back).
  all_call_expressions: FxHashMap<(u128, Span), Option<&'a MemberExpr<'a>>>,
  /// Cheap source-site rejection before hashing an ordinary member subtree.
  real_callee_spans: FxHashMap<Span, u32>,
  /// The member expressions that are the callee of some entry of [`Self::all_call_expressions`], bucketed by their structural key.
  /// DUMMY generated sites share only the DUMMY entry, never an authored member value read of the same shape.
  callee_members: FxHashMap<u128, Vec<CalleeMemberSites<'a>>>,
}

impl<'a> CallExpressionState<'a> {
  /// The registry key of a call. A generated call (DUMMY span) is keyed by
  /// its whole structure; an authored one by its span, callee and argument
  /// count, which tell apart any calls that could share a span, without
  /// hashing the arguments (every call of the module is registered, and a
  /// call's arguments hold every call nested in it).
  fn registry_key(call: &CallExpr<'_>) -> (u128, Span) {
    if is_dummy(call.span) {
      return (stable_hash_unspanned_call(call), call.span);
    }
    // SWC's `Callee::Super` hashed as 1; `import()` is not a call in oxc.
    let callee = match &call.callee {
      Expr::Super(_) => 1,
      expr => stable_hash_unspanned(expr),
    };
    let arity = call.arguments.len() as u128;
    (
      callee.rotate_left(17) ^ arity.wrapping_mul(0x9e37_79b9_7f4a_7c15),
      call.span,
    )
  }

  fn add_call_expression(&mut self, allocator: &'a Allocator, call_expr: &CallExpr<'a>) {
    let key = Self::registry_key(call_expr);
    let callee = Self::callee_member(&call_expr.callee).map(|member| alloc_keep(member, allocator));

    if let Some(replaced) = self.all_call_expressions.insert(key, callee)
      && let Some(replaced) = replaced
    {
      self.release_member(replaced);
    }

    let Some(member) = callee else {
      return;
    };
    let member_span = member.span();
    if !is_dummy(member_span) {
      *self.real_callee_spans.entry(member_span).or_default() += 1;
    }

    let bucket = self
      .callee_members
      .entry(stable_hash_unspanned_member(member))
      .or_default();

    match bucket
      .iter_mut()
      .find(|candidate| member_eq_ignore_span(candidate.member, member))
    {
      Some(candidate) => *candidate.sites.entry(member_span).or_default() += 1,
      None => bucket.push(CalleeMemberSites {
        member,
        sites: FxHashMap::from_iter([(member_span, 1)]),
      }),
    }
  }

  fn is_member_callee(&self, member: &MemberExpr<'_>) -> bool {
    let member_span = member.span();
    if !is_dummy(member_span) && !self.real_callee_spans.contains_key(&member_span) {
      return false;
    }
    #[cfg(test)]
    self
      .member_hash_queries
      .set(self.member_hash_queries.get() + 1);
    self
      .callee_members
      .get(&stable_hash_unspanned_member(member))
      .is_some_and(|bucket| {
        bucket.iter().any(|candidate| {
          candidate.sites.contains_key(&member_span)
            && member_eq_ignore_span(candidate.member, member)
        })
      })
  }

  fn replace_call_expression(
    &mut self,
    allocator: &'a Allocator,
    call: &CallExpr<'_>,
    ast: &Expr<'a>,
  ) {
    if let Some(removed) = self.all_call_expressions.remove(&Self::registry_key(call))
      && let Some(removed) = removed
    {
      self.release_member(removed);
    }

    if let Expr::CallExpression(call_expr) = ast {
      self.add_call_expression(allocator, call_expr);
    }
  }

  /// The member expression `callee` is, where it is one.
  fn callee_member<'b>(callee: &'b Expr<'a>) -> Option<&'b MemberExpr<'a>> {
    callee.as_member_expression()
  }

  /// Drops one occurrence of `member` from its bucket, forgetting the bucket once nothing holds it.
  fn release_member(&mut self, member: &MemberExpr<'_>) {
    let member_span = member.span();
    if !is_dummy(member_span)
      && let Some(count) = self.real_callee_spans.get_mut(&member_span)
    {
      *count -= 1;
      if *count == 0 {
        self.real_callee_spans.remove(&member_span);
      }
    }
    let key = stable_hash_unspanned_member(member);
    let bucket = self.callee_members.entry(key).or_default();

    bucket.retain_mut(|candidate| {
      if member_eq_ignore_span(candidate.member, member)
        && let Some(count) = candidate.sites.get_mut(&member_span)
      {
        *count -= 1;
        if *count == 0 {
          candidate.sites.remove(&member_span);
        }
      }
      !candidate.sites.is_empty()
    });

    if bucket.is_empty() {
      self.callee_members.remove(&key);
    }
  }
}

#[cfg(test)]
#[path = "tests/callee_span_prefilter_tests.rs"]
mod callee_span_prefilter_tests;

#[cfg(test)]
#[path = "tests/deferred_call_keys_tests.rs"]
mod deferred_call_keys_tests;

#[derive(Clone, Debug, Default)]
pub(crate) struct CacheState<'a> {
  css_property_seen: FxHashMap<String, String>,
  short_filename_cache: FxHashMap<String, String>,
  default_marker_values: Option<Rc<FlatCompiledStyles>>,
  /// The function maps the `keyframes`, `positionTry` and `viewTransitionClass` calls evaluate their argument with, built on the first call of the module that asks for one.
  rule_call_function_maps: RuleCallFunctionMaps<'a>,
}

impl<'a> CacheState<'a> {
  fn cached_default_marker_values(&self) -> Option<&Rc<FlatCompiledStyles>> {
    self.default_marker_values.as_ref()
  }

  fn insert_default_marker_values(&mut self, values: Rc<FlatCompiledStyles>) {
    self.default_marker_values = Some(values);
  }

  fn cached_short_filename(&self, absolute_path: &str) -> Option<&str> {
    self
      .short_filename_cache
      .get(absolute_path)
      .map(String::as_str)
  }

  fn insert_short_filename(&mut self, absolute_path: String, short_filename: String) {
    self
      .short_filename_cache
      .insert(absolute_path, short_filename);
  }
}

/// The structural key of `expr` where it is a call, and nothing where it is anything else -- what the call indexes are keyed by, spelled once for the four places that move an entry between keys.
/// The identifier a callee reads members of (through parentheses and type wrappers), if
/// it is one: calls whose keys agree read the same callee, so the same root.
fn callee_root<'b>(callee: &'b Expr<'_>) -> Option<&'b str> {
  let mut expr = callee;
  loop {
    expr = match expr {
      Expr::ParenthesizedExpression(inner) => &inner.expression,
      Expr::TSAsExpression(inner) => &inner.expression,
      Expr::TSSatisfiesExpression(inner) => &inner.expression,
      Expr::TSNonNullExpression(inner) => &inner.expression,
      Expr::TSTypeAssertion(inner) => &inner.expression,
      Expr::TSInstantiationExpression(inner) => &inner.expression,
      Expr::StaticMemberExpression(member) => &member.object,
      Expr::ComputedMemberExpression(member) => &member.object,
      Expr::PrivateFieldExpression(member) => &member.object,
      Expr::Identifier(ident) => return Some(ident.name.as_str()),
      _ => return None,
    };
  }
}

fn call_key_of(expr: Option<&Expr<'_>>) -> Option<u128> {
  expr.and_then(call_key_of_expr)
}

/// Compute an expression's lookup key.
/// Read bare, a parenthesized initializer was recorded under no key at all and the call it holds was never found.
fn call_key_of_expr(expr: &Expr<'_>) -> Option<u128> {
  match normalize_expr(expr) {
    Expr::CallExpression(call) => Some(stable_hash_unspanned_call(call)),
    _ => None,
  }
}

/// The earliest of `candidates` that `confirm` accepts.
fn earliest_confirmed(candidates: &[usize], confirm: impl Fn(usize) -> bool) -> Option<usize> {
  if candidates.is_sorted() {
    return candidates
      .iter()
      .copied()
      .find(|position| confirm(*position));
  }

  candidates
    .iter()
    .copied()
    .filter(|position| confirm(*position))
    .min()
}

/// Where the module's hoisted `class` and `function` declarations are, keyed by the binding each one declares.
/// That is quadratic in a module of many components, and it bought nothing: the order of the lists was never read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpaqueDeclarationKind {
  VariableDeclarator,
  Identifier,
}

impl OpaqueDeclarationKind {
  pub fn babel_node_kind(self) -> &'static str {
    match self {
      Self::VariableDeclarator => "VariableDeclarator",
      Self::Identifier => "Identifier",
    }
  }
}

/// Exact source attribution for an unsupported declaration, keyed by its Id.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OpaqueDeclarationFault {
  pub kind: OpaqueDeclarationKind,
  pub span: Span,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct DeclarationState<'a> {
  class_names: FxHashMap<Id<'a>, Span>,
  function_names: FxHashMap<Id<'a>, Span>,
  opaque_faults: FxHashMap<Id<'a>, OpaqueDeclarationFault>,
}

impl<'a> DeclarationState<'a> {
  fn add_class_name_declaration(&mut self, ident: &impl IdentLike<'a>) {
    self
      .class_names
      .entry(ident.to_id())
      .or_insert(ident.ident_span());
  }

  fn add_function_name_declaration(&mut self, ident: &impl IdentLike<'a>) {
    self
      .function_names
      .entry(ident.to_id())
      .or_insert(ident.ident_span());
  }

  /// Where the hoisted `class` binding `ident` names was declared, if one was.
  fn class_name_declaration(&self, ident: &impl IdentLike<'a>) -> Option<Span> {
    self.class_names.get(&ident.to_id()).copied()
  }

  /// Where the hoisted `function` binding `ident` names was declared, if one was.
  fn function_name_declaration(&self, ident: &impl IdentLike<'a>) -> Option<Span> {
    self.function_names.get(&ident.to_id()).copied()
  }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct StyleInjectionState<'a> {
  inject_import_inserted: Option<InjectImportIdents<'a>>,
  /// Deduplicated stylex metadata in first-occurrence order.
  metadata: OnceCell<IndexMap<String, IndexSet<MetaData>>>,
  /// Every rule in the order the transform produced it, repeats included.
  reported_rules: Vec<MetaData>,
  /// Transient dedup map for theme side-effect imports queued under `InsertionSlot::ThemeImports`.
  queued_theme_imports: Vec<&'a Statement<'a>>,
  /// Which rules are already queued under which `InsertionSlot::BeforeDecl(key)`, so a rule registered twice against one statement is injected once.
  queued_decl_rules: FxHashSet<(u128, u128)>,
}

impl StyleInjectionState<'_> {
  fn metadata(&self) -> &IndexMap<String, IndexSet<MetaData>> {
    self.metadata.get_or_init(|| {
      let mut metadata = IndexMap::default();
      if !self.reported_rules.is_empty() {
        metadata.insert(
          "stylex".to_owned(),
          self.reported_rules.iter().cloned().collect::<IndexSet<_>>(),
        );
      }
      metadata
    })
  }

  fn reported_rules(&self) -> &[MetaData] {
    &self.reported_rules
  }
}

#[derive(Clone, Debug)]
struct DeclarationInitializer<'a> {
  span: Span,
  /// The declarator's initializer, the arena node the state holds.
  value: Option<&'a Expr<'a>>,
}

/// What theme-import resolution learned about package.json files in one
/// transform. Keyed by path bytes: a path spelled differently is looked up
/// again.
#[derive(Clone, Debug, Default)]
struct PackageLookups {
  /// `get_package_name_and_path` answers, by file path.
  roots: FxHashMap<String, Option<(Option<String>, String)>>,
  /// For each path a walk to the closest `package.json` passed, the folder it found.
  dirs: FxHashMap<Vec<u8>, Option<std::path::PathBuf>>,
  /// The `name` of each `package.json` read.
  names: FxHashMap<Vec<u8>, Option<String>>,
}

#[derive(Clone, Debug)]
pub struct StateManager<'a> {
  /// The builder of the file being compiled: every node the state holds lives in its arena.
  builder: SharedBuilder<'a>,
  /// Where compiler callbacks handed to the host are kept while the transform runs.
  callback_scope: Option<crate::callback_scope::CallbackScope<'a>>,
  /// Fresh contexts for identifiers the core generates with a mark of their own.
  pub ctxt_gen: CtxtGen,
  evaluation_heap: Rc<std::cell::RefCell<EvaluationHeap<'a>>>,
  /// `import_path_resolver` answers, by importing file and import path.
  import_resolutions: Rc<std::cell::RefCell<FxHashMap<String, ImportPathResolution>>>,
  /// While discovery records declarators: the positions of those whose initializer is a call,
  /// not yet in `declaration_call_index` (see `defer_call_keys`).
  deferred_call_keys: Option<Vec<usize>>,
  /// The callee root names of the call initializers `settle_call_keys` left out of
  /// `declaration_call_index`.
  unindexed_call_roots: FxHashSet<String>,
  /// After the discovery walk and until the top-level expressions are recorded: the sorted
  /// starts of every span the walk changed, so a declarator it did not change is known to read
  /// as its copy taken before (`holds_declaration`).
  discovery_changes: Option<Vec<u32>>,
  /// Theme-import resolution's package lookups, kept for this transform.
  package_lookups: std::cell::RefCell<PackageLookups>,
  pub(crate) plugin_pass: PluginPass,

  /// The source file the compiler parsed, when the host makes it available.
  pub input_source_file: Option<Arc<SourceFile>>,

  pub(crate) imports: ImportState<'a>,
  pub export_id: Option<String>,

  /// Sources of every import declaration in the module, in body order and including type-only imports.
  pub existing_import_sources: Vec<String>,

  /// Names of every identifier bound anywhere in the module (import locals, var/let/const declarators, function/class names, params).
  pub bound_names: FxHashSet<String>,

  /// How many module-level names each stem has given out, for [`StateManager::next_hoisted_ident`].
  hoisted_ident_counts: FxHashMap<String, usize>,

  /// For each name bound by a non-import declaration (var/let/const, function/class names, params), the source spans of the scopes in which it is bound.
  pub local_rebinding_scopes: FxHashMap<String, Vec<Span>>,

  pub(crate) module_source: ModuleSourceState<'a>,

  pub(crate) declarations_state: DeclarationState<'a>,
  /// The declarators, as arena nodes the state holds; a write replaces an entry with a new node.
  pub(crate) declarations: Vec<&'a VarDeclarator<'a>>,
  /// Per position in [`Self::declarations`]: the key of the declarator's initializer when it is a
  /// call (the call index's key), and the declarator's own `stable_hash_unspanned_declarator`,
  /// made on first need. Recorded declarators are immutable arena nodes, so their keys never
  /// change; a write that replaces one resets its entry.
  declaration_keys: Vec<DeclarationKeys>,
  /// Position in [`Self::declarations`] of the declarator binding each named `Id`, so a reference resolves with one hash probe instead of a scan of every declarator in the module.
  declaration_index: Rc<FxHashMap<Id<'a>, usize>>,
  /// Immutable initializer handles, created once per indexed declaration and invalidated by its initializer writer.
  declaration_initializers: Rc<FxHashMap<usize, DeclarationInitializer<'a>>>,
  /// Strong immutable owners for the initializer identities admitted to memo keys.
  /// An arbitrary temporary expression address is never admitted.
  initializer_roots: Rc<FxHashMap<usize, (u64, &'a Expr<'a>)>>,
  next_initializer_id: u64,
  evaluation_input_revision: u64,
  /// Indexed declarator positions for each initializer call.
  declaration_call_index: Rc<CandidateIndex<u128, usize>>,
  /// Declarator positions indexed by source span.
  declaration_span_index: Rc<CandidateIndex<Span, usize>>,
  /// Bindings rebound after their declaration — an assignment, update, destructuring or loop target.
  /// Keyed by full `Id` (`(Atom, SyntaxContext)`), so a write to a shadowing binding never deopts the outer one.
  pub binding_reassignments: Rc<FxHashSet<Id<'a>>>,
  /// Bindings whose referenced value is mutated in place — `obj.x = 1`, `arr.push(…)`, `delete obj.x`, `Object.assign(obj, …)`.
  pub binding_mutations: Rc<FxHashSet<Id<'a>>>,
  /// Bindings whose referenced value is written to further down a member chain than the reference implementation's `isMutated` looks: `obj.a.b = 1` records `obj` here where `obj.a = 1` records it in [`Self::binding_mutations`].
  pub binding_deep_mutations: Rc<FxHashSet<Id<'a>>>,
  /// Declared bindings keyed by full symbol and SyntaxContext identity.
  pub declared_bindings: Rc<FxHashSet<Id<'a>>>,
  pub(crate) top_level_expressions: Vec<TopLevelExpression<'a>>,
  /// Positions in [`Self::top_level_expressions`] of the entries that *are* a given call.
  top_level_call_index: Rc<CandidateIndex<u128, usize>>,
  /// Positions in [`Self::top_level_expressions`] of the entries bound to each name.
  top_level_name_index: Rc<CandidateIndex<Atom, usize>>,
  /// Where each call in the module is written, filled by `fill_call_positions` and read through the three predicates below.
  call_positions: Rc<CallPositions>,
  pub(crate) call_expressions: CallExpressionState<'a>,
  /// The evaluator's memo: what each subtree folded to, under each import mode.
  pub seen: FxHashMap<SeenKey<'a>, Rc<SeenValue<'a>>>,
  /// How many expression levels the evaluator is currently inside.
  pub evaluation_depth: usize,
  /// Whether the fold in progress refused because it ran out of budget.
  /// The flag is not being conservative about the unwind, it is compensating for a flag that never comes back.
  pub depth_refused: bool,
  /// Whether the current lookup is a speculative foldability check.
  pub speculating: bool,
  pub(crate) cache: CacheState<'a>,
  /// What the diagnostics remembered about this file: the spans they already resolved and the bindings their refusals are about.
  diagnostic_memo: DiagnosticMemo,
  /// Maps a JSX spread expression to the JSX attributes that replace it.
  pub(crate) jsx_spread_attr_exprs_map:
    FxHashMap<u128, Vec<(&'a Expr<'a>, Vec<&'a JSXAttributeItem<'a>>)>>,

  pub style_map: FxHashMap<String, Rc<StylesObjectMap>>,
  pub(crate) style_vars: FxHashMap<String, &'a VarDeclarator<'a>>,
  /// Names in [`Self::style_vars`] whose declarator is initialised by a given call.
  style_var_call_index: Rc<CandidateIndex<u128, String>>,

  /// Map of local identifier -> imported name for `@stylexjs/atoms` imports.
  pub atom_imports: FxHashMap<Id<'a>, String>,

  /// Map of `stylex.create` variable name -> set of namespace names that are dynamic style functions (e.g.
  pub dynamic_style_namespaces: FxHashMap<String, FxHashSet<String>>,

  pub style_vars_to_keep: IndexSet<StyleVarsToKeep<'a>>,

  /// Reference graph from each top-level declarator to the set of declarators it directly references in its initializer / body.
  pub decl_uses: FxHashMap<DeclId<'a>, FxHashSet<DeclId<'a>>>,

  /// Declarators that must always survive cleanup, regardless of in-graph references.
  pub roots: FxHashSet<DeclId<'a>>,

  /// Names a Flow type reads as values (`typeof x`). The front end erases
  /// those types from the AST, so a top-level declarator with such a name is
  /// a root: Babel counts the type's reference and keeps it.
  pub flow_type_value_names: FxHashSet<String>,

  /// Transient live-set computed by [`compute_live_set`] at the start of `finalize_module`.
  /// Each `DeclId` in the set must survive the sweep; it holds only declarators in `decl_uses`, as those absent from it entirely survive via the "not-in-graph ⇒ keep by default" fallback.
  pub live_set: FxHashSet<DeclId<'a>>,

  pub in_stylex_create: bool,

  pub options: StyleXStateOptions,
  pub(crate) injection: StyleInjectionState<'a>,

  /// Single ordered buffer of slot-tagged items waiting to be merged into the module body once consumer transforms complete.
  pub(crate) pending_module_items: Vec<PendingInsertion<'a>>,
  current_statement_anchor: Option<Span>,
  module_root_bindings: FxHashSet<Id<'a>>,

  pub other_injected_css_rules: InjectableStylesMap,
  /// How many times the file has filed a nested rule, counting every filing rather than every distinct name.
  nested_rules_filed: u64,
  pub(crate) top_imports: Vec<&'a ImportDecl<'a>>,
  /// Import and specifier positions indexed by full binding Id.
  top_import_index: Rc<CandidateIndex<Id<'a>, (usize, usize)>>,
  /// The module's `export { … }` declarations, as arena clones (SWC kept a set of clones).
  pub named_exports: Vec<NamedExport<'a>>,

  pub cycle: TransformationCycle,
  /// Function maps an evaluation's memo keys refer to by address, held for the life of the module so no address is reused by a different map while a memo entry still names it.
  kept_function_maps: Vec<Rc<FunctionMap<'a>>>,
  /// Addresses of `kept_function_maps`, so keeping a map is O(1).
  kept_function_map_addresses: FxHashSet<usize>,
}

impl<'a> StateManager<'a> {
  /// A state for one file, whose nodes live in `allocator`.
  pub fn new(allocator: &'a Allocator, stylex_options: StyleXOptions) -> Self {
    let options = StyleXStateOptions::from(stylex_options);

    Self {
      callback_scope: None,
      builder: SharedBuilder(Rc::new(AstBuilder::new(allocator))),
      ctxt_gen: CtxtGen::default(),
      plugin_pass: PluginPass::default(),
      evaluation_heap: Rc::default(),
      import_resolutions: Rc::default(),
      package_lookups: Default::default(),
      discovery_changes: None,
      deferred_call_keys: None,
      unindexed_call_roots: FxHashSet::default(),
      kept_function_maps: Vec::new(),
      kept_function_map_addresses: FxHashSet::default(),
      input_source_file: None,
      imports: ImportState::default(),
      existing_import_sources: vec![],
      bound_names: FxHashSet::default(),
      hoisted_ident_counts: FxHashMap::default(),
      local_rebinding_scopes: FxHashMap::default(),
      style_map: FxHashMap::default(),
      style_vars: FxHashMap::default(),
      style_var_call_index: Rc::default(),
      atom_imports: FxHashMap::default(),
      dynamic_style_namespaces: FxHashMap::default(),
      style_vars_to_keep: IndexSet::default(),
      decl_uses: FxHashMap::default(),
      roots: FxHashSet::default(),
      flow_type_value_names: FxHashSet::default(),
      live_set: FxHashSet::default(),
      export_id: None,

      seen: FxHashMap::default(),
      evaluation_depth: 0,
      depth_refused: false,
      speculating: false,
      cache: CacheState::default(),
      diagnostic_memo: DiagnosticMemo::default(),
      module_source: ModuleSourceState::default(),

      top_imports: vec![],
      top_import_index: Rc::default(),
      named_exports: Vec::new(),

      declarations: vec![],
      declaration_keys: vec![],
      declaration_index: Rc::default(),
      declaration_initializers: Rc::default(),
      initializer_roots: Rc::default(),
      next_initializer_id: 0,
      evaluation_input_revision: 0,
      declaration_call_index: Rc::default(),
      declaration_span_index: Rc::default(),
      declarations_state: DeclarationState::default(),
      binding_reassignments: Rc::default(),
      binding_mutations: Rc::default(),
      binding_deep_mutations: Rc::default(),
      declared_bindings: Rc::default(),
      top_level_expressions: vec![],
      top_level_call_index: Rc::default(),
      top_level_name_index: Rc::default(),
      call_positions: Rc::new(CallPositions::default()),
      call_expressions: CallExpressionState::default(),
      jsx_spread_attr_exprs_map: FxHashMap::default(),

      in_stylex_create: false,
      options,

      injection: StyleInjectionState::default(),
      pending_module_items: vec![],
      current_statement_anchor: None,
      module_root_bindings: FxHashSet::default(),

      other_injected_css_rules: IndexMap::default(),
      nested_rules_filed: 0,

      cycle: TransformationCycle::Discover,
    }
  }

  /// A state manager that holds `options` and exports under `export_id`, which is the whole of what a transformer unit test sets on one.
  #[doc(hidden)]
  pub fn for_test(
    allocator: &'a Allocator,
    export_id: Option<&str>,
    options: StyleXStateOptions,
  ) -> Self {
    Self {
      export_id: export_id.map(str::to_string),
      options,
      ..Self::new(allocator, StyleXOptions::default())
    }
  }

  /// A state over a fresh arena that lives for the rest of the process, with default options.
  #[doc(hidden)]
  pub fn leaked_default() -> StateManager<'static> {
    StateManager::new(Box::leak(Box::default()), StyleXOptions::default())
  }

  /// The arena of the file being compiled.
  #[inline]
  pub fn allocator(&self) -> &'a Allocator {
    GetAllocator::allocator(&*self.builder.0)
  }

  /// The builder every node the state makes is built with.
  #[inline]
  pub fn builder(&self) -> &AstBuilder<'a> {
    &self.builder.0
  }

  /// How many levels a walk may descend before it refuses the expression as too deeply nested.
  pub fn evaluation_ceiling(&self) -> usize {
    MAX_EVALUATION_DEPTH.clamped(self.options.max_evaluation_depth)
  }

  /// How long a string the evaluator may build or carry, in UTF-16 code units.
  pub fn character_ceiling(&self) -> usize {
    MAX_FOLDED_CHARACTERS.clamped(self.options.max_folded_characters)
  }

  /// How many array elements and object properties one fold may build or carry.
  pub fn entry_ceiling(&self) -> usize {
    MAX_FOLDED_ENTRIES.clamped(self.options.max_folded_entries)
  }

  pub fn set_plugin_pass(&mut self, plugin_pass: PluginPass) {
    self.plugin_pass = plugin_pass;
  }

  pub fn metadata(&self) -> &IndexMap<String, IndexSet<MetaData>> {
    self.injection.metadata()
  }

  /// Keeps `functions` alive until the module is done (see `kept_function_maps`).
  pub fn keep_evaluation_functions(&mut self, functions: Rc<FunctionMap<'a>>) {
    if self
      .kept_function_map_addresses
      .insert(Rc::as_ptr(&functions) as usize)
    {
      self.kept_function_maps.push(functions);
    }
  }

  /// Registers the compiler callbacks this transform hands its host in `scope`, which keeps
  /// the arena alive for them.
  pub fn set_callback_scope(&mut self, scope: crate::callback_scope::CallbackScope<'a>) {
    self.callback_scope = Some(scope);
  }

  /// The scope compiler callbacks handed to the host are registered in, when the transform
  /// has one.
  pub fn callback_scope(&self) -> Option<&crate::callback_scope::CallbackScope<'a>> {
    self.callback_scope.as_ref()
  }

  /// The embedding host, when the transform runs under one (see `StyleXOptionsParams::host_environment`).
  pub fn host_environment(&self) -> Option<&stylex_structures::stylex_env::HostEnvironment> {
    self.options.core.host_environment.as_ref()
  }

  /// The rules this file reports, in order and with repeats (see `StyleInjectionState::reported_rules`).
  pub fn reported_rules(&self) -> &[MetaData] {
    self.injection.reported_rules()
  }

  pub fn add_call_expression(&mut self, call_expr: &CallExpr<'a>) {
    self
      .call_expressions
      .add_call_expression(self.allocator(), call_expr);
  }

  pub fn is_member_call_callee(&self, member: &MemberExpr<'_>) -> bool {
    self.call_expressions.is_member_callee(member)
  }

  /// Which kind of declaration binds `ident`, if either does.
  pub fn declared_as(&self, ident: &impl IdentLike<'a>) -> Option<DeclarationType> {
    if self.class_name_declaration(ident).is_some() {
      return Some(DeclarationType::Class);
    }

    if self.function_name_declaration(ident).is_some() {
      return Some(DeclarationType::Function);
    }

    None
  }

  /// These records never provide a value or override a parameter overlay.
  pub fn adopt_opaque_declaration_faults(
    &mut self,
    faults: FxHashMap<Id<'a>, OpaqueDeclarationFault>,
  ) {
    self.declarations_state.opaque_faults = faults;
  }

  /// The source node an unsupported binding resolves to, not a name lookup.
  pub fn opaque_declaration_fault(
    &self,
    ident: &impl IdentLike<'a>,
  ) -> Option<OpaqueDeclarationFault> {
    self
      .declarations_state
      .opaque_faults
      .get(&ident.to_id())
      .copied()
  }

  pub fn adopt_binding_writes(&mut self, writes: BindingWrites<'a>) {
    self.binding_reassignments = Rc::new(writes.reassignments);
    self.binding_mutations = Rc::new(writes.mutations);
    self.binding_deep_mutations = Rc::new(writes.deep_mutations);
    self.declared_bindings = Rc::new(writes.declared);
  }

  /// The declarators that the top level of the module binds, in source order.
  pub fn declarations(&self) -> &[&'a VarDeclarator<'a>] {
    &self.declarations
  }

  /// Appends a declarator (an arena clone, contexts kept) and records where it went.
  pub fn push_declaration(&mut self, declarator: &VarDeclarator<'a>) {
    let origin = std::ptr::from_ref(declarator) as usize;
    let declarator: &'a VarDeclarator<'a> = alloc_keep(declarator, self.allocator());
    self.push_declaration_node(declarator);
    if let Some(keys) = self.declaration_keys.last_mut() {
      keys.origin = Some(origin);
    }
  }

  /// Leaves the call keys of the declarators recorded from now on to `settle_call_keys`:
  /// hashing a call initializer (a component wrapped in `memo(...)`, say) can cost as much
  /// as the declarator, and only StyleX calls are looked up.
  pub fn defer_call_keys(&mut self) {
    if self.deferred_call_keys.is_none() {
      self.deferred_call_keys = Some(Vec::new());
    }
  }

  /// Indexes the call initializers recorded since `defer_call_keys` whose callee's root
  /// identifier is one of `roots` or is not an identifier; the others are left out, and a
  /// lookup of a call with such a root reads the declarators instead.
  pub fn settle_call_keys(&mut self, roots: &FxHashSet<&str>) {
    let Some(deferred) = self.deferred_call_keys.take() else {
      return;
    };
    for position in deferred {
      let Some(call) = self
        .declarations
        .get(position)
        .and_then(|decl| init_call(decl))
      else {
        continue;
      };
      match callee_root(&call.callee) {
        Some(root) if !roots.contains(root) => {
          if !self.unindexed_call_roots.contains(root) {
            self.unindexed_call_roots.insert(root.to_owned());
          }
        },
        _ => {
          let key = stable_hash_unspanned_call(call);
          Rc::make_mut(&mut self.declaration_call_index).record(key, position);
        },
      }
    }
  }

  /// [`Self::push_declaration`] for a node already in the arena and owned by no tree.
  pub fn push_declaration_node(&mut self, declarator: &'a VarDeclarator<'a>) {
    let position = self.declarations.len();
    self.seen.clear();
    self.evaluation_input_revision = self.evaluation_input_revision.wrapping_add(1);

    if let Some(binding) = binding_of(declarator) {
      Rc::make_mut(&mut self.declaration_index)
        .entry(binding.to_id())
        .or_insert(position);
    }

    let init_call_key = match &mut self.deferred_call_keys {
      Some(deferred) => {
        if init_call(declarator).is_some() {
          deferred.push(position);
        }
        None
      },
      None => call_key_of(declarator.init.as_ref()),
    };
    if let Some(key) = init_call_key {
      Rc::make_mut(&mut self.declaration_call_index).record(key, position);
    }

    Rc::make_mut(&mut self.declaration_span_index).record(declarator.span, position);

    self.declarations.push(declarator);
    self
      .declaration_keys
      .resize_with(position, DeclarationKeys::default);
    self
      .declaration_keys
      .push(DeclarationKeys::new(declarator, init_call_key));
  }

  /// [`Self::holds_declaration`] for a declarator of the program the discovery walk has not
  /// yet entered: one recorded as a copy of this very node reads the same, as nothing has
  /// changed the node since (the walk changes only what it has entered).
  pub(crate) fn holds_unvisited_declaration(&self, declarator: &VarDeclarator<'_>) -> bool {
    let address = std::ptr::from_ref(declarator) as usize;
    let copied = self
      .declaration_span_index
      .candidates(|| declarator.span)
      .iter()
      .any(|position| {
        self
          .declaration_keys
          .get(*position)
          .is_some_and(|keys| keys.origin == Some(address))
      });
    if copied {
      debug_assert!(
        self.holds_declaration(declarator),
        "a declarator copied before the discovery walk entered it changed"
      );
      return true;
    }
    self.holds_declaration(declarator)
  }

  /// Sets (or clears) the spans the discovery walk changed (see `discovery_changes`); a
  /// dummy span among them leaves it unset.
  pub fn set_discovery_changes(&mut self, changes: Option<impl Iterator<Item = Span>>) {
    self.discovery_changes = changes.and_then(|changes| {
      let mut starts = Vec::new();
      for span in changes {
        if span.end <= span.start {
          return None;
        }
        starts.push(span.start);
      }
      starts.sort_unstable();
      Some(starts)
    });
  }

  /// Whether a declarator written at `declarator`'s position and reading the same is already recorded -- the question the discovery cycle asks before storing one.
  pub(crate) fn holds_declaration(&self, declarator: &VarDeclarator<'_>) -> bool {
    // A copy of this very node that the discovery walk left unchanged reads the same.
    if self.unchanged_declaration_copy(declarator).is_some() {
      debug_assert!(
        self.holds_declaration_by_key(declarator),
        "a declarator the discovery walk logged no change in changed"
      );
      return true;
    }
    self.holds_declaration_by_key(declarator)
  }

  /// While `discovery_changes` is set: the recorded copy of `declarator` (this very node), if
  /// the discovery walk logged no change in it, so the copy still reads as it does.
  pub fn unchanged_declaration_copy(
    &self,
    declarator: &VarDeclarator<'_>,
  ) -> Option<&'a VarDeclarator<'a>> {
    let changes = self.discovery_changes.as_ref()?;
    let first = changes.partition_point(|&at| at < declarator.span.start);
    if changes
      .get(first)
      .is_some_and(|&at| at < declarator.span.end)
    {
      return None;
    }
    let address = std::ptr::from_ref(declarator) as usize;
    self
      .declaration_span_index
      .candidates(|| declarator.span)
      .iter()
      .find(|position| {
        self
          .declaration_keys
          .get(**position)
          .is_some_and(|keys| keys.origin == Some(address))
      })
      .and_then(|position| self.declarations.get(*position).copied())
  }

  /// [`Self::holds_declaration`] by comparing the declarators' keys.
  fn holds_declaration_by_key(&self, declarator: &VarDeclarator<'_>) -> bool {
    let wanted = OnceCell::new();
    let found = self
      .declaration_span_index
      .candidates(|| declarator.span)
      .iter()
      .any(|position| {
        self.declarations.get(*position).is_some_and(|recorded| {
          self.declaration_key(*position, recorded)
            == *wanted.get_or_init(|| stable_hash_unspanned_declarator(declarator))
        })
      });

    debug_assert_eq!(
      found,
      self.declarations.iter().any(|recorded| {
        recorded.span == declarator.span && declarator_eq_ignore_span(recorded, declarator)
      }),
      "`declaration_span_index` disagrees with `declarations`; something grew \
       the list without going through `push_declaration`"
    );

    found
  }

  /// The `stable_hash_unspanned_declarator` of the declarator recorded at `position`, kept once made.
  fn declaration_key(&self, position: usize, recorded: &VarDeclarator<'a>) -> u128 {
    match self.declaration_keys.get(position) {
      Some(keys) => keys.declarator_key(recorded),
      None => stable_hash_unspanned_declarator(recorded),
    }
  }

  /// Replaces the initializer of the declarator at `position`, keeping the call index beside it in step.
  pub fn set_declaration_init(&mut self, position: usize, init: Expr<'a>) {
    self.replace_declaration_init(position, init, None);
  }

  /// [`Self::set_declaration_init`], given the key the replaced initializer is recorded under when the caller already holds it.
  fn replace_declaration_init(
    &mut self,
    position: usize,
    init: Expr<'a>,
    replaced_key: Option<u128>,
  ) {
    let allocator = self.allocator();
    let Some(declarator) = self.declarations.get_mut(position) else {
      return;
    };

    debug_assert!(
      self.deferred_call_keys.is_none(),
      "an initializer is replaced while call keys are deferred"
    );
    let recorded = call_key_of_expr(&init);
    // Copy on write: a snapshot may still hold the replaced node.
    let replaced: &'a VarDeclarator<'a> = declarator;
    *declarator = allocator.alloc(with_init(replaced, init, allocator));
    if let Some(keys) = self.declaration_keys.get_mut(position) {
      *keys = DeclarationKeys::new(declarator, recorded);
    }

    Rc::make_mut(&mut self.declaration_call_index).move_entry(
      replaced_key.or_else(|| call_key_of(replaced.init.as_ref())),
      recorded,
      position,
    );
    // Invalidate entries before releasing the immutable owner witnessing keys.
    self.seen.clear();
    self.evaluation_input_revision = self.evaluation_input_revision.wrapping_add(1);
    if let Some(snapshot) = Rc::make_mut(&mut self.declaration_initializers).remove(&position)
      && let Some(owner) = snapshot.value
    {
      Rc::make_mut(&mut self.initializer_roots).remove(&(owner as *const Expr<'a> as usize));
    }
  }

  /// Appends an import declaration and records where each name it binds went.
  pub fn push_top_import(&mut self, import: &ImportDecl<'a>) {
    let import: &'a ImportDecl<'a> = alloc_keep(import, self.allocator());
    self.push_top_import_node(import);
  }

  /// [`Self::push_top_import`] for a node already in the arena and owned by no tree.
  pub fn push_top_import_node(&mut self, import: &'a ImportDecl<'a>) {
    let position = self.top_imports.len();

    for (specifier_position, specifier) in import.specifiers.iter().flatten().enumerate() {
      Rc::make_mut(&mut self.top_import_index).record(
        local_binding_of(specifier).to_id(),
        (position, specifier_position),
      );
    }

    self.top_imports.push(import);
  }

  /// The import declaration and the specifier that bind `ident`, earliest first.
  pub fn import_binding(
    &self,
    ident: &impl IdentLike<'a>,
  ) -> Option<(&'a ImportDecl<'a>, &'a ImportSpecifier<'a>)> {
    let found = self
      .top_import_index
      .candidates(|| ident.to_id())
      .iter()
      .filter(|(import, specifier)| {
        self
          .specifier_at(*import, *specifier)
          .is_some_and(|specifier| local_binding_of(specifier).to_id() == ident.to_id())
      })
      .min()
      .and_then(|(import, specifier)| {
        self
          .top_imports
          .get(*import)
          .copied()
          .zip(self.specifier_at(*import, *specifier))
      });

    debug_assert_eq!(
      found.is_some(),
      self.top_imports.iter().any(|import| {
        import
          .specifiers
          .iter()
          .flatten()
          .any(|specifier| local_binding_of(specifier).to_id() == ident.to_id())
      }),
      "`top_import_index` disagrees with `top_imports` about `{}`; something \
       grew the list without going through `push_top_import`",
      ident.sym()
    );

    found
  }

  fn specifier_at(&self, import: usize, specifier: usize) -> Option<&'a ImportSpecifier<'a>> {
    let import: &'a ImportDecl<'a> = self.top_imports.get(import)?;
    import.specifiers.as_ref()?.get(specifier)
  }

  /// Appends a top-level expression and records the call it is, if it is one.
  pub(crate) fn push_top_level_expression(&mut self, expression: TopLevelExpression<'a>) {
    let position = self.top_level_expressions.len();

    if let Some(key) = call_key_of_expr(expression.1) {
      Rc::make_mut(&mut self.top_level_call_index).record(key, position);
    }

    if let Some(name) = &expression.2 {
      Rc::make_mut(&mut self.top_level_name_index).record(name.clone(), position);
    }

    self.top_level_expressions.push(expression);
  }

  /// Replaces the expression recorded at `position`, keeping the call index in step.
  #[cfg(test)]
  pub(crate) fn set_top_level_expr(&mut self, position: usize, expr: Expr<'a>) {
    self.replace_top_level_expr(position, expr, None);
  }

  /// `set_top_level_expr`, given the replaced expression's key when the caller already holds it.
  fn replace_top_level_expr(
    &mut self,
    position: usize,
    expr: Expr<'a>,
    replaced_key: Option<u128>,
  ) {
    let allocator = self.allocator();
    let Some(entry) = self.top_level_expressions.get_mut(position) else {
      return;
    };

    let recorded = call_key_of_expr(&expr);
    let replaced = std::mem::replace(&mut entry.1, allocator.alloc(expr));

    Rc::make_mut(&mut self.top_level_call_index).move_entry(
      replaced_key.or_else(|| call_key_of_expr(replaced)),
      recorded,
      position,
    );
  }

  /// Records the declarator `name` is bound by, and the call it is initialised by.
  pub fn insert_style_var(&mut self, name: String, declarator: &VarDeclarator<'a>) {
    let declarator: &'a VarDeclarator<'a> = alloc_keep(declarator, self.allocator());
    self.insert_style_var_node(name, declarator);
  }

  /// [`Self::insert_style_var`] for a node already in the arena and owned by no tree.
  pub fn insert_style_var_node(&mut self, name: String, declarator: &'a VarDeclarator<'a>) {
    let recorded = call_key_of(declarator.init.as_ref());
    let replaced = self.style_vars.insert(name.clone(), declarator);

    Rc::make_mut(&mut self.style_var_call_index).move_entry(
      call_key_of(replaced.and_then(|decl| decl.init.as_ref())),
      recorded,
      name,
    );
  }

  /// Replaces the initializer of the declarator bound to `name`, keeping the call index in step.
  #[cfg(test)]
  pub(crate) fn set_style_var_init(&mut self, name: String, init: Expr<'a>) {
    self.replace_style_var_init(name, init, None);
  }

  /// `set_style_var_init`, given the replaced initializer's key when the caller already holds it.
  fn replace_style_var_init(&mut self, name: String, init: Expr<'a>, replaced_key: Option<u128>) {
    let allocator = self.allocator();
    let Some(declarator) = self.style_vars.get_mut(&name) else {
      return;
    };

    let recorded = call_key_of_expr(&init);
    let replaced: &'a VarDeclarator<'a> = declarator;
    *declarator = allocator.alloc(with_init(replaced, init, allocator));

    Rc::make_mut(&mut self.style_var_call_index).move_entry(
      replaced_key.or_else(|| call_key_of(replaced.init.as_ref())),
      recorded,
      name,
    );
  }

  /// Indexed declaration metadata plus a retained, immutable initializer.
  pub fn declaration_parts(
    &mut self,
    ident: &impl IdentLike<'a>,
  ) -> Option<(Span, Option<&'a Expr<'a>>)> {
    let position = *self.declaration_index.get(&ident.to_id())?;
    if let Some(snapshot) = self.declaration_initializers.get(&position) {
      return Some((snapshot.span, snapshot.value));
    }
    let declaration: &'a VarDeclarator<'a> = self.declarations.get(position)?;
    // The declarator is an arena node the state holds and never mutates, so its initializer is
    // the retained, immutable owner SWC cloned into an `Rc`.
    let snapshot = DeclarationInitializer {
      span: declaration.span,
      value: declaration.init.as_ref(),
    };
    if let Some(owner) = snapshot.value {
      let id = self.next_initializer_id;
      self.next_initializer_id = id.checked_add(1)?;
      Rc::make_mut(&mut self.initializer_roots)
        .insert(owner as *const Expr<'a> as usize, (id, owner));
    }
    let result = (snapshot.span, snapshot.value);
    Rc::make_mut(&mut self.declaration_initializers).insert(position, snapshot);
    Some(result)
  }

  pub fn retained_initializer_site(&self, expression: &Expr<'_>) -> Option<u64> {
    let address = expression as *const Expr<'_> as usize;
    self.initializer_roots.get(&address).map(|(id, _)| *id)
  }

  pub fn evaluation_input_revision(&self) -> u64 {
    self.evaluation_input_revision
  }

  /// Look up the declarator for a full binding Id.
  pub fn declaration_of(&self, ident: &impl IdentLike<'a>) -> Option<&'a VarDeclarator<'a>> {
    let found = self
      .declaration_index
      .get(&ident.to_id())
      .and_then(|position| self.declarations.get(*position))
      .copied();

    debug_assert!(
      found.is_some()
        == self
          .declarations
          .iter()
          .any(|declarator| binding_of(declarator)
            .is_some_and(|binding| binding.to_id() == ident.to_id())),
      "`declaration_index` disagrees with `declarations` about `{}`; something \
       grew the list without going through `push_declaration`",
      ident.sym()
    );

    found
  }

  /// The `file:line` annotation's short filename for `absolute_path`, if a previous style in this file already asked for it.
  pub fn cached_short_filename(&self, absolute_path: &str) -> Option<&str> {
    self.cache.cached_short_filename(absolute_path)
  }

  /// The default marker's compiled values, if a previous call in this file already asked for them.
  pub fn cached_default_marker_values(&self) -> Option<&Rc<FlatCompiledStyles>> {
    self.cache.cached_default_marker_values()
  }

  /// Keeps `values` as this file's default marker.
  pub fn insert_cached_default_marker_values(&mut self, values: Rc<FlatCompiledStyles>) {
    self.cache.insert_default_marker_values(values);
  }

  /// The function map a rule call already built for `helpers`, where the module has handled such a call before.
  pub fn cached_rule_call_function_map(
    &mut self,
    helpers: RuleCallHelpers,
  ) -> Option<&Rc<FunctionMap<'a>>> {
    self.cache.rule_call_function_maps.slot(helpers).as_ref()
  }

  /// Keeps `map` as the answer for every later call that asks for `helpers`.
  pub fn insert_cached_rule_call_function_map(
    &mut self,
    helpers: RuleCallHelpers,
    map: Rc<FunctionMap<'a>>,
  ) {
    *self.cache.rule_call_function_maps.slot(helpers) = Some(map);
  }

  pub fn insert_cached_short_filename(&mut self, absolute_path: String, short_filename: String) {
    self
      .cache
      .insert_short_filename(absolute_path, short_filename);
  }

  pub fn add_class_name_declaration(&mut self, ident: &impl IdentLike<'a>) {
    self.declarations_state.add_class_name_declaration(ident);
  }

  pub fn add_function_name_declaration(&mut self, ident: &impl IdentLike<'a>) {
    self.declarations_state.add_function_name_declaration(ident);
  }

  /// Where the hoisted `class` binding `ident` names was declared, if one was.
  pub fn class_name_declaration(&self, ident: &impl IdentLike<'a>) -> Option<Span> {
    self.declarations_state.class_name_declaration(ident)
  }

  /// Where the hoisted `function` binding `ident` names was declared, if one was.
  pub fn function_name_declaration(&self, ident: &impl IdentLike<'a>) -> Option<Span> {
    self.declarations_state.function_name_declaration(ident)
  }

  pub fn has_import_paths(&self) -> bool {
    self.imports.has_import_paths()
  }

  /// Whether any identifier named `name` is bound anywhere in the module.
  pub fn has_binding(&self, name: &str) -> bool {
    self.bound_names.contains(name)
  }

  /// The next free module-level name built on `stem`, for an expression the compiler lifts to the top of the file.
  pub fn next_hoisted_ident(&mut self, stem: &str) -> IdentifierReference<'a> {
    let stem = babel_uid_hint(stem);
    loop {
      let count = self.hoisted_ident_counts.entry(stem.clone()).or_default();
      let index = *count;
      *count += 1;
      let suffix = if index >= 11 {
        Some(index - 1)
      } else if index >= 9 {
        Some(index - 9)
      } else if index >= 1 {
        Some(index + 1)
      } else {
        None
      };
      let mut name = format!("_{stem}");
      if let Some(suffix) = suffix {
        name.push_str(&suffix.to_string());
      }
      if self.bound_names.insert(name.clone()) {
        return stylex_ast::ast::factories::create_ident(&self.builder.0, &name);
      }
    }
  }

  /// Whether `name` is bound by a non-import declaration whose scope encloses `site` — i.e. a local binding that shadows an imported `stylex` name at that `sx` site.
  pub fn is_locally_rebound_at(&self, name: &str, site: Span) -> bool {
    self.local_rebinding_scopes.get(name).is_some_and(|scopes| {
      scopes
        .iter()
        .any(|scope| scope.start <= site.start && scope.end >= site.end)
    })
  }

  /// Whether `ident`'s binding is rebound anywhere in the module.
  pub fn has_binding_reassignment(&self, ident: &impl IdentLike<'a>) -> bool {
    self.binding_reassignments.contains(&ident.to_id())
  }

  /// Whether the value `ident`'s binding references is mutated in place anywhere in the module.
  pub fn has_binding_mutation(&self, ident: &impl IdentLike<'a>) -> bool {
    self.binding_mutations.contains(&ident.to_id())
  }

  /// Whether the value `ident`'s binding references is written to further down a member chain than upstream's `isMutated` looks.
  pub fn has_deep_binding_mutation(&self, ident: &impl IdentLike<'a>) -> bool {
    self.binding_deep_mutations.contains(&ident.to_id())
  }

  /// Whether this module declares a binding `ident` refers to.
  pub fn declares_binding(&self, ident: &impl IdentLike<'a>) -> bool {
    self.declared_bindings.contains(&ident.to_id())
  }

  /// Seeds an empty replacement entry for a JSX spread expression seen during discovery.
  /// The expression is stored alongside its (initially empty) replacement so later lookups can confirm structural equality and never act on a bare hash collision.
  pub fn seed_jsx_spread_expr(&mut self, expr: &Expr<'a>) {
    let key = stable_hash_unspanned(expr);
    let allocator = self.allocator();
    let bucket = self.jsx_spread_attr_exprs_map.entry(key).or_default();

    if !bucket
      .iter()
      .any(|(seen, _)| seen.span() == expr.span() && expr_eq_ignore_span(seen, expr))
    {
      bucket.push((alloc_keep(expr, allocator), Vec::new()));
    }
  }

  /// Whether `call` was recorded as a JSX spread expression during discovery, confirmed by root span and structural (`eq_ignore_span`) match.
  pub fn has_jsx_spread_call(&self, call: &CallExpr<'_>) -> bool {
    let key = stable_hash_unspanned_call(call);
    self
      .jsx_spread_attr_exprs_map
      .get(&key)
      .is_some_and(|bucket| {
        bucket
          .iter()
          .any(|(seen, _)| matches!(seen, Expr::CallExpression(seen_call) if seen_call.span == call.span && call_eq_ignore_span(seen_call, call)))
      })
  }

  /// Records the replacement JSX attributes for a `stylex.props(...)` call previously seeded as a JSX spread.
  pub fn set_jsx_spread_replacement(
    &mut self,
    call: &CallExpr<'_>,
    attrs: Vec<&'a JSXAttributeItem<'a>>,
  ) -> bool {
    let key = stable_hash_unspanned_call(call);

    let Some((_, replacement)) = self
      .jsx_spread_attr_exprs_map
      .get_mut(&key)
      .and_then(|bucket| {
        bucket
          .iter_mut()
          .find(|(seen, _)| matches!(seen, Expr::CallExpression(seen_call) if seen_call.span == call.span && call_eq_ignore_span(seen_call, call)))
      })
    else {
      return false;
    };

    *replacement = attrs;

    true
  }

  /// Looks up the replacement JSX attributes recorded for a spread expression, confirming structural equality so a hash collision can never return a different expression's attributes.
  pub fn jsx_spread_replacement(&self, expr: &Expr<'_>) -> Option<&[&'a JSXAttributeItem<'a>]> {
    let key = stable_hash_unspanned(expr);
    self
      .jsx_spread_attr_exprs_map
      .get(&key)?
      .iter()
      .find(|(seen, _)| seen.span() == expr.span() && expr_eq_ignore_span(seen, expr))
      .map(|(_, replacement)| replacement.as_slice())
  }

  pub fn insert_import_path(&mut self, source_path: String) {
    self.imports.insert_import_path(source_path);
  }

  pub fn insert_stylex_import(&mut self, import_source: ImportSources) {
    self.imports.insert_stylex_import(import_source);
  }

  pub fn stylex_imports(&self) -> &IndexSet<ImportSources> {
    self.imports.stylex_imports()
  }

  pub fn is_regular_stylex_import(&self, ident_sym: &str) -> bool {
    self.stylex_imports().iter().any(|import_source| {
      matches!(import_source, ImportSources::Regular(regular) if regular.as_str() == ident_sym)
    })
  }

  /// The directory the compilation runs in, where there is one.
  pub fn cwd(&self) -> Option<Cow<'_, Path>> {
    match &self.plugin_pass.cwd {
      Some(cwd) => Some(Cow::Borrowed(cwd.as_path())),
      None => env::current_dir().ok().map(Cow::Owned),
    }
  }

  /// The namespaces `ident` names, where it names a style variable this module declared.
  pub fn style_var_namespaces(&self, ident: &impl IdentLike<'a>) -> Option<&Rc<StylesObjectMap>> {
    let namespaces = self.style_map.get(ident.sym().as_str())?;

    self
      .style_vars
      .get(ident.sym().as_str())
      .and_then(|decl| binding_of(decl))
      .is_some_and(|bind_ident| bind_ident.to_id() == ident.to_id())
      .then_some(namespaces)
  }

  pub fn is_style_var_ident(&self, ident: &impl IdentLike<'a>) -> bool {
    self.style_var_namespaces(ident).is_some()
  }

  /// Check if an import of the given kind contains the given symbol.
  pub(crate) fn has_stylex_api_import(&self, kind: ImportKind, sym: &str) -> bool {
    self.imports.has_stylex_api_import(kind, sym)
  }

  /// Insert a symbol into the import set for the given kind.
  pub fn insert_stylex_api_import(&mut self, kind: ImportKind, sym: Atom) {
    self.imports.insert_stylex_api_import(kind, sym);
  }

  pub fn record_authored_import_span(&mut self, span: Span) {
    self.imports.authored_import_order.push(span);
  }

  pub fn insert_stylex_namespace_binding(&mut self, id: Id<'a>) {
    self.imports.namespace_bindings.insert(id);
  }

  pub fn insert_stylex_api_binding(&mut self, kind: ImportKind, id: Id<'a>) {
    self.imports.api_bindings.insert(id, kind);
  }

  pub fn namespace_bindings(&self) -> &IndexSet<Id<'a>> {
    &self.imports.namespace_bindings
  }

  /// The names of every StyleX namespace and API binding (any cycle's).
  pub fn stylex_binding_names(&self) -> impl Iterator<Item = &str> + '_ {
    self
      .imports
      .namespace_bindings
      .iter()
      .chain(self.imports.api_bindings.keys())
      .map(|id| id.0.as_str())
  }

  pub fn matches_namespace(&self, ident: &impl IdentLike<'a>) -> bool {
    self.imports.namespace_bindings.contains(&ident.to_id())
  }

  pub fn matches_method(&self, ident: &impl IdentLike<'a>, kind: ImportKind) -> bool {
    self.imports.api_bindings.get(&ident.to_id()) == Some(&kind)
  }

  pub fn is_stylex_binding_for_current_cycle(&self, ident: &impl IdentLike<'a>) -> bool {
    if self.matches_namespace(ident) {
      return true;
    }
    let consumed = match self.cycle {
      TransformationCycle::TransformProducers => false,
      TransformationCycle::TransformConsumers => true,
      _ => return false,
    };
    self
      .imports
      .api_bindings
      .get(&ident.to_id())
      .is_some_and(|kind| kind.is_read_by_the_consuming_cycle() == consumed)
  }

  /// Get the import set for the given kind, if any entries exist.
  pub fn get_stylex_api_import(&self, kind: ImportKind) -> Option<&AtomHashSet> {
    self.imports.get_stylex_api_import(kind)
  }

  /// Check if any import of the given kinds contains the given symbol.
  pub fn any_stylex_api_import_contains(&self, kinds: &[ImportKind], sym: &str) -> bool {
    kinds
      .iter()
      .any(|kind| self.has_stylex_api_import(*kind, sym))
  }

  pub fn is_stylex_namespace_import(&self, ident_sym: &str) -> bool {
    self
      .stylex_imports()
      .iter()
      .any(|import_source| match import_source {
        ImportSources::Regular(regular) => regular.as_str() == ident_sym,
        ImportSources::Named(named) => named.r#as.as_str() == ident_sym,
      })
  }

  /// Whether `ident_sym` names StyleX in the cycle that is running.
  pub fn is_stylex_import_for_current_cycle(&self, ident_sym: &str) -> bool {
    let consumed = match self.cycle {
      TransformationCycle::TransformProducers => false,
      TransformationCycle::TransformConsumers => true,

      _ => return self.is_stylex_namespace_import(ident_sym),
    };

    if self.is_stylex_namespace_import(ident_sym) {
      return true;
    }

    self
      .imports
      .has_stylex_api_import_for_the_consuming_cycle(ident_sym, consumed)
  }

  /// Registers the `env` option on `function_map`, under every name the module can reach it by.
  pub fn apply_stylex_env(&self, function_map: &mut FunctionMap<'a>) {
    if self.options.env.is_empty() {
      return;
    }

    let env = Rc::clone(&self.options.env);

    for name in self.stylex_imports() {
      let member_expression = function_map
        .member_expressions
        .entry(name.clone())
        .or_default();

      member_expression.insert(
        STYLEX_ENV.into(),
        Box::new(crate::functions::FunctionConfigType::EnvObject(env.clone())),
      );
    }

    if let Some(env_imports) = self.get_stylex_api_import(ImportKind::Env) {
      for name in env_imports {
        function_map.identifiers.insert(
          name.clone(),
          Box::new(crate::functions::FunctionConfigType::EnvObject(env.clone())),
        );
      }
    }
  }

  /// Where the module being transformed starts, for turning a compiled call's position into a file offset.
  pub fn input_module_base(&self) -> Option<ModuleBase> {
    self.module_source.input_module_base
  }

  /// Records that base, once, as the module walk begins.
  pub fn set_input_module_base(&mut self, base: ModuleBase) {
    self.module_source.input_module_base = Some(base);
  }

  /// Keeps a copy of `module` where this build needs one.
  pub fn keep_module_source_copy(&mut self, module: &Program<'a>, debug_build: bool) {
    if debug_build || !self.options.use_real_file_for_source {
      let copy: &'a Program<'a> = alloc_keep(module, self.allocator());
      self.set_seen_module_source_code(copy, None);
    }
  }

  /// Sets the source code module (marks as not yet normalized)
  pub fn set_seen_module_source_code(
    &mut self,
    module: &'a Program<'a>,
    source_file: Option<Arc<SourceFile>>,
  ) {
    self
      .module_source
      .set_seen_module_source_code(module, source_file);
  }

  pub fn import_as(&self, import: &str) -> Option<&str> {
    for import_source in &self.options.import_sources {
      match import_source {
        ImportSources::Regular(_) => {},
        ImportSources::Named(named) => {
          if named.from.eq(import) {
            return Some(named.r#as.as_str());
          }
        },
      }
    }

    None
  }

  pub fn is_import_source(&self, import: &str) -> bool {
    self
      .options
      .import_sources
      .iter()
      .any(|import_source| match import_source {
        ImportSources::Regular(regular) => regular.as_str() == import,
        ImportSources::Named(named) => named.from.as_str() == import,
      })
  }

  /// Borrowing iterator over configured import-source module paths, in order.
  pub fn import_source_names(&self) -> impl Iterator<Item = &str> {
    self
      .options
      .import_sources
      .iter()
      .map(|import_source| match import_source {
        ImportSources::Regular(regular) => regular.as_str(),
        ImportSources::Named(named) => named.from.as_str(),
      })
  }

  /// Borrowing iterator over the local names of discovered value-level stylex namespace/default imports, in discovery order.
  pub fn stylex_import_names(&self) -> impl Iterator<Item = &str> {
    self
      .stylex_imports()
      .iter()
      .map(|import_source| match import_source {
        ImportSources::Regular(regular) => regular.as_str(),
        ImportSources::Named(named) => named.r#as.as_str(),
      })
  }

  pub fn is_test(&self) -> bool {
    self.options.test
  }

  pub fn is_dev(&self) -> bool {
    self.options.dev
  }
  pub fn is_debug(&self) -> bool {
    self.options.debug
  }

  pub fn enable_inlined_conditional_merge(&self) -> bool {
    self.options.enable_inlined_conditional_merge
  }

  /// Provides the parsed input source file so span positions can be resolved without re-parsing.
  pub fn set_input_source_file(&mut self, source_file: Arc<SourceFile>) {
    if self
      .input_source_file
      .as_ref()
      .is_none_or(|previous| !Arc::ptr_eq(previous, &source_file))
    {
      self.seen.clear();
      self.evaluation_input_revision = self.evaluation_input_revision.wrapping_add(1);
      self.declaration_initializers = Rc::default();
      self.initializer_roots = Rc::default();
    }
    self.input_source_file = Some(source_file);
  }

  pub fn get_short_filename(&self) -> String {
    extract_filename_from_path(&self.plugin_pass.filename)
  }
  pub fn get_filename(&self) -> &str {
    extract_path(&self.plugin_pass.filename)
  }
  pub fn get_filename_for_hashing(
    &self,
    package_json_seen: &mut FxHashMap<String, PackageJsonExtended>,
  ) -> Option<String> {
    let filename = self.get_filename();

    let unstable_module_resolution = &self.options.unstable_module_resolution;
    let theme_file_extension = unstable_module_resolution
      .theme_file_extension()
      .unwrap_or(".stylex");

    if filename.is_empty() {
      return None;
    }

    let consts_file_extension = [theme_file_extension, CONSTS_FILE_EXTENSION].concat();

    let is_theme_file = matches_file_suffix(theme_file_extension, filename);
    let is_consts_only_file = matches_file_suffix(&consts_file_extension, filename);

    if !is_theme_file && !is_consts_only_file {
      return None;
    }

    match unstable_module_resolution {
      CheckModuleResolution::Haste { .. } => {
        let filename = FileName::Real(filename.into());
        extract_filename_with_ext_from_path(&filename).map(|s| s.to_string())
      },
      // `custom`: the host's `getCanonicalFilePath` names the file, as the Babel plugin asks it; a throw there aborts the transform.
      CheckModuleResolution::Custom { .. } => match self
        .options
        .core
        .import_resolver
        .as_ref()
        .map(|resolver| resolver.canonical_file_path(filename))
      {
        Some(Ok(Some(path))) => Some(path),
        Some(Err(error)) => stylex_panic!("{}", error),
        Some(Ok(None)) | None => Some(self.get_canonical_file_path(filename, package_json_seen)),
      },
      CheckModuleResolution::CommonJs { .. } | CheckModuleResolution::CrossFileParsing { .. } => {
        Some(self.common_js_canonical_name(filename, package_json_seen))
      },
      // The Babel plugin hashes no file name without a module resolution.
      CheckModuleResolution::Unconfigured => None,
    }
  }
  /// The canonical name of `file_path` under `commonJS` resolution (and `experimental_crossFileParsing`, which resolves as it).
  fn common_js_canonical_name(
    &self,
    file_path: &str,
    package_json_seen: &mut FxHashMap<String, PackageJsonExtended>,
  ) -> String {
    match self
      .options
      .core
      .import_resolver
      .as_ref()
      .map(|resolver| resolver.canonical_file_path(file_path))
    {
      Some(Ok(Some(name))) => name,
      Some(Err(error)) => stylex_panic!("{}", error),
      Some(Ok(None)) | None => self.get_canonical_file_path(file_path, package_json_seen),
    }
  }

  pub fn get_package_name_and_path(
    filepath: &str,
    package_json_seen: &mut FxHashMap<String, PackageJsonExtended>,
  ) -> Option<(Option<String>, String)> {
    let folder = Path::new(filepath).parent()?;
    let package_json_path = find_closest_package_json_folder(Path::new(filepath));

    if let Some(package_json_path) = package_json_path {
      let name = get_package_json_name(&package_json_path, package_json_seen);

      Some((name, package_json_path.to_string_lossy().into_owned()))
    } else {
      if folder.parent().is_some() && !folder.as_os_str().is_empty() {
        StateManager::<'static>::get_package_name_and_path(
          folder.to_string_lossy().as_ref(),
          package_json_seen,
        )
      } else {
        None
      }
    }
  }
  /// [`StateManager::get_package_name_and_path`], answered once per file path
  /// in a transform (as `import_path_resolver` answers once per import).
  fn package_name_and_path(
    &self,
    filepath: &str,
    package_json_seen: &mut FxHashMap<String, PackageJsonExtended>,
  ) -> Option<(Option<String>, String)> {
    // A callback the transform runs (a resolver, a host environment, a debug file namer, the
    // legacy `debugFilePath`, or any `env` entry, whose values are built by callbacks too) may
    // change the filesystem between two lookups: each lookup then reads it afresh, as
    // `get_package_name_and_path` does.
    if !self.keeps_package_lookups() {
      return StateManager::<'static>::get_package_name_and_path(filepath, package_json_seen);
    }
    if let Some(found) = self.package_lookups.borrow().roots.get(filepath) {
      return found.clone();
    }
    let found = self.package_name_and_path_walk(filepath, package_json_seen);
    self
      .package_lookups
      .borrow_mut()
      .roots
      .insert(filepath.to_owned(), found.clone());
    found
  }

  /// Whether no callback can run during this transform, so its package lookups may be kept
  /// for it: no host resolver, host environment, debug file namer or `debugFilePath`, and no
  /// `env` entry (every kind runs a callback when read).
  fn keeps_package_lookups(&self) -> bool {
    let core = &self.options.core;
    core.import_resolver.is_none()
      && core.host_environment.is_none()
      && core.debug_file_namer.is_none()
      && core.debug_file_path.is_none()
      && core.env.is_empty()
  }

  /// [`StateManager::get_package_name_and_path`], with the walks and the
  /// `package.json` reads this transform already made kept.
  fn package_name_and_path_walk(
    &self,
    filepath: &str,
    package_json_seen: &mut FxHashMap<String, PackageJsonExtended>,
  ) -> Option<(Option<String>, String)> {
    let folder = Path::new(filepath).parent()?;

    if let Some(package_json_path) = self.closest_package_json_folder(Path::new(filepath)) {
      let file = package_json_path.join("package.json");
      let known = self
        .package_lookups
        .borrow()
        .names
        .get(file.as_os_str().as_encoded_bytes())
        .cloned();
      let name = match known {
        Some(name) => name,
        None => {
          let name = package_json_name_at(&file, &package_json_path, package_json_seen);
          self
            .package_lookups
            .borrow_mut()
            .names
            .insert(file.into_os_string().into_encoded_bytes(), name.clone());
          name
        },
      };
      Some((name, package_json_path.to_string_lossy().into_owned()))
    } else {
      if folder.parent().is_some() && !folder.as_os_str().is_empty() {
        self.package_name_and_path_walk(folder.to_string_lossy().as_ref(), package_json_seen)
      } else {
        None
      }
    }
  }

  /// `find_closest_package_json_folder(path)`: the first of `path` and its
  /// ancestors holding a `package.json`, probed once per transform.
  fn closest_package_json_folder(&self, path: &Path) -> Option<std::path::PathBuf> {
    let mut passed: Vec<&Path> = Vec::new();
    let mut current = Some(path);
    let mut found = None;
    while let Some(dir) = current {
      if let Some(known) = self
        .package_lookups
        .borrow()
        .dirs
        .get(dir.as_os_str().as_encoded_bytes())
      {
        found = known.clone();
        break;
      }
      passed.push(dir);
      if std::fs::metadata(dir.join("package.json")).is_ok() {
        found = Some(dir.to_path_buf());
        break;
      }
      current = dir.parent();
    }
    let dirs = &mut self.package_lookups.borrow_mut().dirs;
    for dir in passed {
      dirs.insert(dir.as_os_str().as_encoded_bytes().to_vec(), found.clone());
    }
    found
  }

  pub(crate) fn get_canonical_file_path(
    &self,
    file_path: &str,
    package_json_seen: &mut FxHashMap<String, PackageJsonExtended>,
  ) -> String {
    if let Some(pkg_info) = self.package_name_and_path(file_path, package_json_seen) {
      let (package_name, package_dir) = pkg_info;

      let package_dir_path = Path::new(&package_dir);
      let file_path = Path::new(file_path);

      let normalized_path = relative_path(file_path, package_dir_path)
        .to_string_lossy()
        .replace('\\', "/");

      return format!(
        "{}:{}",
        package_name.unwrap_or_else(|| "_unknown_name_".to_string()),
        normalized_path
      );
    }

    if let Some(root_dir) = self.options.unstable_module_resolution.root_dir() {
      return relative_path(Path::new(file_path), Path::new(root_dir))
        .to_string_lossy()
        .replace('\\', "/");
    }

    let file_name = Path::new(file_path)
      .file_name()
      .unwrap_or_default()
      .to_string_lossy();

    format!("_unknown_path_:{}", file_name)
  }

  pub fn import_path_resolver(
    &self,
    import_path: &str,
    package_json_seen: &mut FxHashMap<String, PackageJsonExtended>,
  ) -> ImportPathResolution {
    // Without a host resolver, the answer depends only on the import path
    // and the filesystem, so it is computed once per transform.
    let memoize = self.options.core.import_resolver.is_none();
    let key = memoize.then(|| [self.get_filename(), "\0", import_path].concat());
    if let Some(key) = &key
      && let Some(resolution) = self.import_resolutions.borrow().get(key)
    {
      return resolution.clone();
    }
    let resolution = self.resolve_import_path(import_path, package_json_seen);
    if let Some(key) = key {
      self
        .import_resolutions
        .borrow_mut()
        .insert(key, resolution.clone());
    }
    resolution
  }

  fn resolve_import_path(
    &self,
    import_path: &str,
    package_json_seen: &mut FxHashMap<String, PackageJsonExtended>,
  ) -> ImportPathResolution {
    let source_file_path = self.get_filename();

    if source_file_path.is_empty() {
      return ImportPathResolution::Unresolved;
    }

    let theme_file_extension = self
      .options
      .unstable_module_resolution
      .theme_file_extension()
      .unwrap_or(".stylex");

    let consts_file_extension = [theme_file_extension, CONSTS_FILE_EXTENSION].concat();

    let is_theme_file = matches_file_suffix(theme_file_extension, import_path);
    let is_consts_only_file = matches_file_suffix(&consts_file_extension, import_path);

    let is_valid_transformed_vars_file =
      matches_file_suffix(TRANSFORMED_VARS_FILE_EXTENSION, import_path);

    if !is_theme_file && !is_valid_transformed_vars_file && !is_consts_only_file {
      return ImportPathResolution::Unresolved;
    }

    if let Some(resolver) = self.options.core.import_resolver.as_ref() {
      let ask_host =
        |resolver: &std::rc::Rc<dyn stylex_structures::import_resolver::ImportResolver>| {
          match resolver.resolve_theme_import(import_path, source_file_path) {
            Ok(Some(path)) => ImportPathResolution::Resolved { path },
            Ok(None) | Err(_) => ImportPathResolution::Unresolved,
          }
        };
      match &self.options.unstable_module_resolution {
        CheckModuleResolution::Custom { .. } => return ask_host(resolver),
        CheckModuleResolution::CommonJs { .. } | CheckModuleResolution::CrossFileParsing { .. } => {
          let aliases = self.options.aliases.as_ref().cloned().unwrap_or_default();
          let root_dir = self.options.unstable_module_resolution.root_dir();
          match native_common_js_resolution(import_path, source_file_path, &aliases, root_dir) {
            NativeResolution::Resolved(path) => {
              return ImportPathResolution::Resolved {
                path: self.common_js_canonical_name(&path, package_json_seen),
              };
            },
            NativeResolution::NeedsHost => return ask_host(resolver),
          }
        },
        _ => {},
      }
    }

    match &self.options.unstable_module_resolution {
      CheckModuleResolution::Unconfigured | CheckModuleResolution::Custom { .. } => {
        ImportPathResolution::Unresolved
      },

      CheckModuleResolution::CommonJs { .. } | CheckModuleResolution::CrossFileParsing { .. } => {
        let filename = self.get_filename();

        // A file outside any package resolves against its own directory, as the Babel plugin's resolver does.
        let root_dir = self
          .package_name_and_path(filename, package_json_seen)
          .map(|(_, root_dir)| root_dir)
          .or_else(|| {
            Path::new(filename)
              .parent()
              .map(|dir| dir.to_string_lossy().into_owned())
          })
          .unwrap_or_default();

        let aliases = self.options.aliases.as_ref().cloned().unwrap_or_default();

        let resolved_file_path = match file_path_resolver(
          import_path,
          source_file_path,
          &root_dir,
          &aliases,
          self.options.unstable_module_resolution.root_dir(),
          package_json_seen,
        ) {
          Ok(resolved_file_path) => resolved_file_path,
          Err(err) => {
            debug!("Could not resolve import path {}: {}", import_path, err);
            return ImportPathResolution::Unresolved;
          },
        };

        debug!("Resolved import path: {}", resolved_file_path);

        let resolved_file_path =
          self.get_canonical_file_path(&resolved_file_path, package_json_seen);

        ImportPathResolution::Resolved {
          path: resolved_file_path,
        }
      },
      CheckModuleResolution::Haste { .. } => ImportPathResolution::Resolved {
        path: add_file_extension(import_path, source_file_path),
      },
    }
  }

  /// The recorded top-level expression that *is* `call`, earliest first.
  pub fn find_top_level_expr(&self, call: &CallExpr<'_>) -> Option<&TopLevelExpression<'a>> {
    let found = self
      .find_top_level_expr_index(call)
      .and_then(|position| self.top_level_expressions.get(position));

    debug_assert_eq!(
      found.is_some(),
      self.top_level_expressions.iter().any(|tpe| {
        matches!(normalize_expr(tpe.1), Expr::CallExpression(recorded) if call_eq_ignore_span(recorded, call))
      }),
      "`top_level_call_index` disagrees with `top_level_expressions`; something \
       changed the list without going through `push_top_level_expression` or \
       `set_top_level_expr`"
    );

    found
  }

  /// Position of the earliest recorded top-level expression that is `call`.
  fn find_top_level_expr_index(&self, call: &CallExpr<'_>) -> Option<usize> {
    self.find_top_level_expr_index_keyed(call, || stable_hash_unspanned_call(call))
  }

  /// [`Self::find_top_level_expr_index`] with the call's key supplied by the caller, which asks the other indexes about the same call.
  fn find_top_level_expr_index_keyed(
    &self,
    call: &CallExpr<'_>,
    call_key: impl FnOnce() -> u128,
  ) -> Option<usize> {
    earliest_confirmed(self.top_level_call_index.candidates(call_key), |position| {
      matches!(self.top_level_expressions.get(position).map(|tpe| normalize_expr(tpe.1)),
          Some(Expr::CallExpression(recorded)) if indexed_call_reads_as(recorded, call))
    })
  }

  /// The recorded top-level expression bound to `name`, if it reads as `expr` does.
  pub fn find_top_level_expr_named(
    &self,
    name: &Atom,
    expr: &Expr<'_>,
  ) -> Option<&TopLevelExpression<'a>> {
    let position = earliest_confirmed(
      self.top_level_name_index.candidates(|| name.clone()),
      |position| {
        self
          .top_level_expressions
          .get(position)
          .is_some_and(|recorded| expr_eq_ignore_span(recorded.1, expr))
      },
    );

    // The scan must not consult the index: it is the independent answer the index is checked against.
    debug_assert_eq!(
      position.is_some(),
      self.top_level_expressions.iter().any(|recorded| {
        recorded.2.as_ref() == Some(name) && expr_eq_ignore_span(recorded.1, expr)
      }),
      "`top_level_name_index` disagrees with `top_level_expressions` about \
       `{name}`; something grew the list without going through \
       `push_top_level_expression`"
    );

    self.top_level_expressions.get(position?)
  }

  /// The name and initializer of the style variable `declarator` is, if the module records one that reads the same.
  pub fn matching_style_var<'declarator>(
    &self,
    declarator: &'declarator VarDeclarator<'a>,
  ) -> Option<(&'declarator BindingIdentifier<'a>, &'declarator Expr<'a>)> {
    let name = binding_of(declarator)?;
    let init = declarator.init.as_ref()?;

    self
      .style_vars
      .get(name.name.as_str())
      .is_some_and(|recorded| declarator_eq_ignore_span(declarator, recorded))
      .then_some((name, init))
  }

  /// Records where the module writes each of its calls.
  pub(crate) fn record_call_positions(&mut self, positions: CallPositions) {
    self.call_positions = Rc::new(positions);
  }

  /// Whether `call` is written at program level -- inside a statement of the module itself, with no function and no second statement around it.
  pub fn is_program_level_call(&self, call: &CallExpr<'_>) -> bool {
    self.call_positions.holds(call.span, Position::ProgramLevel)
  }

  /// Whether `call` is a whole expression statement -- `stylex.create({…});` with nothing reading what it answers.
  pub fn is_bare_call_statement(&self, call: &CallExpr<'_>) -> bool {
    self
      .call_positions
      .holds(call.span, Position::BareStatement)
  }

  /// Whether a type assertion wraps `call` -- `stylex.create({…}) as Styles`.
  pub fn is_type_asserted_call(&self, call: &CallExpr<'_>) -> bool {
    self.call_positions.holds(call.span, Position::TypeAsserted)
  }

  /// Find the top level expression recorded from *this* call node, matched by span.
  pub fn find_top_level_expr_by_span(
    &self,
    call: &CallExpr<'_>,
  ) -> Option<&TopLevelExpression<'a>> {
    if is_dummy(call.span) {
      return None;
    }

    self
      .top_level_expressions
      .iter()
      .find(|TopLevelExpression(_, expr, _)| {
        matches!(normalize_expr(expr), Expr::CallExpression(recorded_call) if recorded_call.span == call.span)
      })
  }

  /// Locate the declarator initialized at this call's real source span.
  pub fn find_call_declaration_index_by_span(&self, call: &CallExpr<'_>) -> Option<usize> {
    if is_dummy(call.span) {
      return None;
    }

    self
      .declarations
      .iter()
      .position(|decl| init_call(decl).is_some_and(|recorded| recorded.span == call.span))
  }

  /// The declarator initialised by *this* call node, for callers that only read it.
  pub fn find_call_declaration_by_span(
    &self,
    call: &CallExpr<'_>,
  ) -> Option<&'a VarDeclarator<'a>> {
    self
      .declarations
      .get(self.find_call_declaration_index_by_span(call)?)
      .copied()
  }

  /// The declarator `call` initialises, earliest first.
  pub fn find_call_declaration(&self, call: &CallExpr<'_>) -> Option<&'a VarDeclarator<'a>> {
    self.find_call_declaration_keyed(call, || stable_hash_unspanned_call(call))
  }

  /// [`Self::find_call_declaration`], with the call's key (its `stable_hash_unspanned_call`) supplied by a caller that asks about the same call more than once.
  pub fn find_call_declaration_keyed(
    &self,
    call: &CallExpr<'_>,
    call_key: impl FnOnce() -> u128,
  ) -> Option<&'a VarDeclarator<'a>> {
    let found = self
      .find_call_declaration_index_keyed(call, call_key)
      .and_then(|position| self.declarations.get(position))
      .copied();

    debug_assert_eq!(
      found.is_some(),
      self.declarations.iter().any(|decl| {
        init_call(decl).is_some_and(|recorded| call_eq_ignore_span(recorded, call))
      }),
      "`declaration_call_index` disagrees with `declarations`; something changed \
       the list without going through `push_declaration` or `set_declaration_init`"
    );

    found
  }

  /// Position of the earliest declarator `call` initialises, with the call's key supplied by the caller.
  fn find_call_declaration_index_keyed(
    &self,
    call: &CallExpr<'_>,
    call_key: impl FnOnce() -> u128,
  ) -> Option<usize> {
    debug_assert!(
      self.deferred_call_keys.is_none(),
      "a call declaration is looked up while call keys are deferred"
    );
    // A call whose callee root names initializers left out of the index (or is no identifier)
    // is matched against every recorded declarator, as the index would have.
    if !self.unindexed_call_roots.is_empty()
      && callee_root(&call.callee).is_none_or(|root| self.unindexed_call_roots.contains(root))
    {
      let key = call_key();
      return self.declarations.iter().position(|decl| {
        init_call(decl).is_some_and(|recorded| stable_hash_unspanned_call(recorded) == key)
      });
    }
    earliest_confirmed(
      self.declaration_call_index.candidates(call_key),
      |position| {
        self
          .declarations
          .get(position)
          .and_then(|decl| init_call(decl))
          .is_some_and(|recorded| indexed_call_reads_as(recorded, call))
      },
    )
  }

  /// Name of the style variable `call` initialises.
  pub fn style_var_for_call_keyed(
    &self,
    call: &CallExpr<'_>,
    call_key: impl FnOnce() -> u128,
  ) -> Option<String> {
    self.find_style_var_name(call, call_key)
  }

  /// The entries the two call indexes hold under `key`, for tests that compare whole states.
  #[cfg(test)]
  pub(crate) fn call_index_candidates(&self, key: u128) -> (Vec<String>, Vec<usize>) {
    (
      self.style_var_call_index.candidates(|| key).to_vec(),
      self.declaration_call_index.candidates(|| key).to_vec(),
    )
  }

  fn find_style_var_name(
    &self,
    call: &CallExpr<'_>,
    call_key: impl FnOnce() -> u128,
  ) -> Option<String> {
    let found = self
      .style_var_call_index
      .candidates(call_key)
      .iter()
      .find(|name| {
        self
          .style_vars
          .get(*name)
          .and_then(|decl| init_call(decl))
          .is_some_and(|recorded| indexed_call_reads_as(recorded, call))
      })
      .cloned();

    debug_assert_eq!(
      found.is_some(),
      self.style_vars.values().any(|decl| {
        init_call(decl).is_some_and(|recorded| call_eq_ignore_span(recorded, call))
      }),
      "`style_var_call_index` disagrees with `style_vars`; something changed the \
       map without going through `insert_style_var` or `set_style_var_init`"
    );

    found
  }

  /// Records that one nested rule has been filed.
  pub fn note_nested_rule_filed(&mut self) {
    self.nested_rules_filed = self.nested_rules_filed.wrapping_add(1);
  }

  /// The filing count the memo compares across one fold.
  pub fn nested_rules_filed(&self) -> u64 {
    self.nested_rules_filed
  }

  /// Puts the rules the calls inside the argument declared in front of `own`, and answers the map the producer registers.
  /// So the producer that holds it must carry it, or the name reaches a stylesheet that defines nothing.
  #[must_use]
  pub fn take_nested_rules_before(&mut self, own: InjectableStylesMap) -> InjectableStylesMap {
    let mut rules = std::mem::take(&mut self.other_injected_css_rules);

    rules.extend(own);

    rules
  }

  /// Files the styles of one call and points the call site at `ast`.
  pub fn register_styles(
    &mut self,
    call: &CallExpr<'_>,
    style: &InjectableStylesMap,
    ast: &Expr<'a>,
    fallback_ast_hash: Option<u128>,
  ) {
    self.register_styles_keyed(call, style, ast, fallback_ast_hash, || {
      stable_hash_unspanned_call(call)
    });
  }

  /// [`Self::register_styles`], with the call's key supplied by a caller that has already asked about the same call.
  pub fn register_styles_keyed(
    &mut self,
    call: &CallExpr<'_>,
    style: &InjectableStylesMap,
    ast: &Expr<'a>,
    fallback_ast_hash: Option<u128>,
    key_of: impl Fn() -> u128,
  ) {
    if style.is_empty() {
      return;
    }

    let metadatas = MetaData::convert_from_injected_styles_map(style);
    let inject_var_ident = self.setup_injection_imports();

    let inject = self.options.runtime_injection.is_some();
    let keys = placement_keys_for(ast, fallback_ast_hash, inject);

    for metadata in metadatas {
      if inject {
        self.add_style_to_inject(&metadata, inject_var_ident, &keys);
      }
      self.add_style(metadata);
    }

    self.update_references(call, ast, key_of);
  }

  /// Points the call site at `ast` without filing styles: a call that compiled to no rules
  /// (`defineVars({ a: null })`) is still read by later calls in the file (`createTheme`).
  pub fn record_compiled_call(&mut self, call: &CallExpr<'_>, ast: &Expr<'a>) {
    self.update_references(call, ast, || stable_hash_unspanned_call(call));
  }

  /// Registers injected styles produced by the atoms transform.
  pub fn register_atom_styles(&mut self, style: &InjectableStylesMap) {
    if style.is_empty() {
      return;
    }

    let metadatas = MetaData::convert_from_injected_styles_map(style);

    let inject_var_ident = if self.options.runtime_injection.is_some() {
      Some(self.setup_injection_imports())
    } else {
      None
    };

    for metadata in metadatas {
      if let Some(inject_var_ident) = inject_var_ident {
        let item = build_atom_inject_item(&self.builder.0, &metadata, inject_var_ident);
        self.queue_at_current_statement(item);
      }

      self.add_style(metadata);
    }
  }

  fn setup_injection_imports(&mut self) -> &'a IdentifierReference<'a> {
    if let Some(idents) = self.injection.inject_import_inserted.as_ref() {
      return idents.var;
    }
    let runtime = self
      .options
      .runtime_injection
      .clone()
      .unwrap_or(RuntimeInjectionState::Boolean(true));
    let (source, name) = match runtime {
      RuntimeInjectionState::Boolean(_) => (DEFAULT_INJECT_PATH.to_owned(), None),
      RuntimeInjectionState::Regular(source) => (source, None),
      RuntimeInjectionState::Named(NamedImportSource { from, r#as }) => (from, Some(r#as)),
    };
    let module_ident: &'a IdentifierReference<'a> = {
      let ident = self.next_hoisted_ident("inject");
      self.allocator().alloc(ident)
    };
    let var_ident: &'a IdentifierReference<'a> = {
      let ident = self.next_hoisted_ident(name.as_deref().unwrap_or("inject"));
      self.allocator().alloc(ident)
    };
    let idents = InjectImportIdents {
      module: module_ident,
      var: var_ident,
    };
    self.injection.inject_import_inserted = Some(idents.clone());
    let InjectImportIdents {
      module: module_ident,
      var: var_ident,
    } = idents;
    let b = &*self.builder.0;
    let import = match &name {
      Some(name) => add_inject_named_import_expression(b, module_ident, name, &source),
      None => add_inject_default_import_expression(b, module_ident, Some(&source)),
    };
    let alias = add_inject_var_decl_expression(b, var_ident, module_ident);
    // Babel's module-import helper reuses only the first value import, and merges a new specifier rather than reusing an existing local binding.
    let compatible = self
      .top_imports
      .iter()
      .find(|import| !is_type_only(import))
      .filter(|import| {
        import_source(import) == Some(source.as_str())
          && !import
            .specifiers
            .iter()
            .flatten()
            .any(|specifier| matches!(specifier, ImportSpecifier::ImportNamespaceSpecifier(_)))
      })
      .map(|import| {
        (
          import.span,
          import
            .specifiers
            .iter()
            .flatten()
            .any(|specifier| matches!(specifier, ImportSpecifier::ImportDefaultSpecifier(_))),
        )
      });
    if let Some((span, has_default)) = compatible {
      let alias_span = if name.is_none() && has_default {
        self
          .imports
          .authored_import_order
          .last()
          .copied()
          .or_else(|| self.top_imports.last().map(|import| import.span))
          .unwrap_or(span)
      } else {
        span
      };
      self.queue_insertion(InsertionSlot::AugmentImport(span), import);
      self.queue_insertion(InsertionSlot::AfterStatement(alias_span), alias);
    } else {
      self.queue_insertion(InsertionSlot::BeforeImports, import);
      self.queue_insertion(InsertionSlot::BeforeImports, alias);
    }
    var_ident
  }

  /// Points every record of `call` at `ast` (arena copies, so a later rewrite of the program
  /// never reaches them).
  fn update_references(&mut self, call: &CallExpr<'_>, ast: &Expr<'a>, key_of: impl Fn() -> u128) {
    let key = OnceCell::new();
    let call_key = || *key.get_or_init(&key_of);
    let allocator = self.allocator();

    if let Some(position) = self.find_call_declaration_index_keyed(call, call_key) {
      self.replace_declaration_init(position, clone_keep(ast, allocator), Some(call_key()));
    }

    if let Some(name) = self.find_style_var_name(call, call_key) {
      self.replace_style_var_init(name, clone_keep(ast, allocator), Some(call_key()));
    }

    if let Some(position) = self.find_top_level_expr_index_keyed(call, call_key) {
      self.replace_top_level_expr(position, clone_keep(ast, allocator), Some(call_key()));
    }

    self
      .call_expressions
      .replace_call_expression(allocator, call, ast);
  }

  fn add_style(&mut self, metadata: MetaData) {
    self.injection.metadata.take();
    self.injection.reported_rules.push(metadata);
  }

  /// Queues the injection call for one rule before each statement it belongs to, once per statement.
  fn add_style_to_inject(
    &mut self,
    metadata: &MetaData,
    inject_var_ident: &'a IdentifierReference<'a>,
    keys: &[u128],
  ) {
    let b = &*self.builder.0;
    let priority = metadata.get_priority();
    let css_ltr = metadata.get_css();
    let css_rtl = metadata.get_css_rtl();
    let const_key = metadata.get_const_key();
    let const_value = metadata.get_const_value();

    // The Babel plugin writes `ltr`, then `rtl` when there is one, then `priority`, then the constant pair.
    let mut stylex_inject_args = vec![create_string_key_value_prop(b, "ltr", css_ltr)];
    if let Some(rtl) = css_rtl {
      stylex_inject_args.push(create_string_key_value_prop(b, "rtl", rtl));
    }
    stylex_inject_args.push(create_key_value_prop(
      b,
      "priority",
      create_number_expr(b, *priority),
    ));

    if let Some(const_key) = const_key
      && let Some(const_value) = const_value
    {
      let const_value = FlatCompiledStylesValue::from_json_text(const_value);

      if !matches!(
        const_value,
        FlatCompiledStylesValue::Null | FlatCompiledStylesValue::Undefined
      ) {
        let const_value_expr = match const_value.as_number() {
          Some(number) => create_js_number_expr(b, number),
          None => create_string_expr(b, &const_value.to_js_text()),
        };

        stylex_inject_args.push(create_string_key_value_prop(b, "constKey", const_key));
        stylex_inject_args.push(create_key_value_prop(b, "constVal", const_value_expr));
      }
    }

    let stylex_inject_obj = create_object_expression(b, stylex_inject_args);

    let rule_key = stable_hash_unspanned(&stylex_inject_obj);

    let item = inject_call_statement(b, inject_var_ident, stylex_inject_obj);

    let mut previous: Option<u128> = None;
    for key in keys {
      if self.injection.queued_decl_rules.insert((*key, rule_key))
        && let Some(previous) = previous.replace(*key)
      {
        self.queue_insertion(InsertionSlot::BeforeDecl(previous), item);
      }
    }
    if let Some(last) = previous {
      self.queue_insertion(InsertionSlot::BeforeDecl(last), item);
    }
  }

  pub fn get_treeshake_compensation(&self) -> bool {
    self.options.treeshake_compensation
  }

  pub fn is_module_root_binding(&self, id: &Id<'a>) -> bool {
    self.module_root_bindings.contains(id)
  }

  pub fn adopt_module_root_bindings(&mut self, ids: FxHashSet<Id<'a>>) {
    self.module_root_bindings = ids;
  }

  pub fn replace_statement_anchor(&mut self, span: Option<Span>) -> Option<Span> {
    std::mem::replace(&mut self.current_statement_anchor, span)
  }

  pub fn current_statement_anchor(&self) -> Option<Span> {
    self.current_statement_anchor
  }

  pub fn queue_before_program_statement(&mut self, span: Span, item: &'a Statement<'a>) {
    let anchor = self.current_statement_anchor.unwrap_or(span);
    let slot = if is_dummy(anchor) {
      InsertionSlot::AfterImports
    } else {
      InsertionSlot::BeforeStatement(anchor)
    };
    self.queue_insertion(slot, item);
  }

  pub fn queue_at_current_statement(&mut self, item: &'a Statement<'a>) {
    self.queue_before_program_statement(self.current_statement_anchor.unwrap_or(DUMMY_SP), item);
  }

  /// Queue a statement (an arena node owned by no tree) for placement in the final module body.
  pub fn queue_insertion(&mut self, slot: InsertionSlot, item: &'a Statement<'a>) {
    self
      .pending_module_items
      .push(PendingInsertion { slot, item });
  }

  /// Whether a refusal raised right now is the evaluated subtree's own answer, and so worth recording against it in the memo.
  pub fn owns_its_refusals(&self) -> bool {
    !self.depth_refused && !self.speculating
  }

  /// Queue a `ThemeImports` item, deduped against earlier queues of the same import.
  pub fn queue_theme_import_if_absent(&mut self, item: &'a Statement<'a>) {
    self.queue_theme_import_at_slot(InsertionSlot::ThemeImports, item);
  }

  pub fn queue_theme_import_at(&mut self, import: &ImportDecl<'a>) {
    let b = &*self.builder.0;
    let item = add_import_expression(b, import_source(import).unwrap_or_default());
    let item: &'a Statement<'a> = match item {
      Statement::ImportDeclaration(mut bare) => {
        bare.source = clone_keep(&import.source, self.allocator());
        bare.source.span = DUMMY_SP;
        self.allocator().alloc(Statement::ImportDeclaration(bare))
      },
      item => self.allocator().alloc(item),
    };
    self.queue_theme_import_at_slot(InsertionSlot::ThemeImportAt(import.span), item);
  }

  fn queue_theme_import_at_slot(&mut self, slot: InsertionSlot, item: &'a Statement<'a>) {
    let source = match item {
      Statement::ImportDeclaration(import) => Some(&import.source.value),
      _ => None,
    };
    if !self.injection.queued_theme_imports.iter().any(|existing| {
      if let Some(source) = source {
        matches!(existing, Statement::ImportDeclaration(import) if &import.source.value == source)
      } else {
        std::ptr::eq(*existing, item)
          || (existing.span() == item.span() && existing.content_eq(item))
      }
    }) {
      self.injection.queued_theme_imports.push(item);
      self.queue_insertion(slot, item);
    }
  }
}

/// Whether `item` is a directive written as a statement: a string literal expression statement.
fn is_string_statement(item: &Statement<'_>) -> bool {
  matches!(item, Statement::ExpressionStatement(statement) if matches!(statement.expression, Expr::StringLiteral(_)))
}

/// Drain `state.pending_module_items` and splice every queued [`PendingInsertion`] into `module_body` according to its slot.
/// oxc keeps the directive prologue in `Program::directives`, so a body this walks holds no
/// directive the parser read; the string-statement checks below only see generated ones.
/// The spans of authored imports a pending insertion will add specifiers to
/// (`InsertionSlot::AugmentImport`), for the emitter's record of changes.
pub fn augmented_import_spans(state: &StateManager<'_>) -> Vec<Span> {
  state
    .pending_module_items
    .iter()
    .filter_map(|insertion| match insertion.slot {
      InsertionSlot::AugmentImport(span) => Some(span),
      _ => None,
    })
    .collect()
}

pub fn flush_pending_insertions<'a>(
  state: &mut StateManager<'a>,
  module_body: &mut ArenaVec<'a, Statement<'a>>,
  runtime_injection: bool,
) {
  if state.pending_module_items.is_empty() {
    return;
  }

  let allocator = state.allocator();
  let b = &*state.builder.0;
  let place = |item: &'a Statement<'a>| clone_keep(item, allocator);
  let pending = std::mem::take(&mut state.pending_module_items);

  let mut prepend_imports: Vec<Statement<'a>> = Vec::new();
  let mut before_imports: Vec<Statement<'a>> = Vec::new();
  let mut theme_imports: Vec<Statement<'a>> = Vec::new();
  let mut after_imports: Vec<Statement<'a>> = Vec::new();
  let mut before_decl: FxHashMap<u128, Vec<Statement<'a>>> = FxHashMap::default();
  let mut before_statements: FxHashMap<Span, Vec<Statement<'a>>> = FxHashMap::default();
  let mut after_statements: FxHashMap<Span, Vec<Statement<'a>>> = FxHashMap::default();
  let mut augmented_imports: FxHashMap<Span, Vec<Statement<'a>>> = FxHashMap::default();

  for PendingInsertion { slot, item } in pending {
    match slot {
      InsertionSlot::PrependImport => prepend_imports.push(place(item)),
      InsertionSlot::BeforeImports => {
        if runtime_injection {
          before_imports.push(place(item));
        }
      },
      InsertionSlot::ThemeImports => theme_imports.push(place(item)),
      InsertionSlot::ThemeImportAt(span) => {
        before_statements.entry(span).or_default().push(place(item))
      },
      InsertionSlot::AfterImports => after_imports.push(place(item)),
      InsertionSlot::BeforeStatement(span) => {
        before_statements.entry(span).or_default().push(place(item))
      },
      InsertionSlot::AfterStatement(span) => {
        after_statements.entry(span).or_default().push(place(item))
      },
      InsertionSlot::AugmentImport(span) => {
        augmented_imports.entry(span).or_default().push(place(item))
      },
      InsertionSlot::BeforeDecl(hash) => {
        if runtime_injection {
          before_decl.entry(hash).or_default().push(place(item));
        }
      },
    }
  }

  let original = std::mem::replace(module_body, ArenaVec::new_in(b));
  let mut themes = IndexMap::<String, Statement<'a>>::default();
  let mut unmatched_themes = Vec::new();
  for item in theme_imports {
    let source = match &item {
      Statement::ImportDeclaration(import) => import_source(import).map(str::to_owned),
      _ => None,
    };
    if let Some(source) = source {
      themes.entry(source).or_insert(item);
    } else {
      unmatched_themes.push(item);
    }
  }
  let mut original_with_insertions: Vec<Statement<'a>> = Vec::with_capacity(
    original.len() + before_statements.values().map(Vec::len).sum::<usize>() + themes.len(),
  );
  for mut item in original {
    let original_span = item.span();
    if let Some(augmentations) = augmented_imports.remove(&original_span) {
      let Statement::ImportDeclaration(target) = &mut item else {
        stylex_panic!("An import augmentation does not name an authored import.");
      };
      for augmentation in augmentations {
        let Statement::ImportDeclaration(source) = augmentation else {
          stylex_panic!("Invalid import augmentation.");
        };
        let mut source = source.unbox();
        if target.source.value != source.source.value {
          stylex_panic!("An import augmentation names a different source.");
        }
        let mut source_specifiers = source
          .specifiers
          .take()
          .unwrap_or_else(|| ArenaVec::new_in(b));
        let target_specifiers = target.specifiers.get_or_insert_with(|| ArenaVec::new_in(b));
        if let Some(ImportSpecifier::ImportDefaultSpecifier(default)) = source_specifiers.first() {
          if target_specifiers
            .iter()
            .any(|specifier| matches!(specifier, ImportSpecifier::ImportDefaultSpecifier(_)))
          {
            let local = clone_keep(&default.local, allocator);
            source_specifiers[0] = ImportSpecifier::ImportSpecifier(ArenaBox::new_in(
              stylex_oxc_ast::ast::ImportSpecifier::new(
                DUMMY_SP,
                ModuleExportName::IdentifierName(stylex_oxc_ast::ast::IdentifierName::new(
                  DUMMY_SP, "default", b,
                )),
                local,
                ImportOrExportKind::Value,
                b,
              ),
              b,
            ));
          } else {
            target_specifiers.insert(0, source_specifiers.remove(0));
          }
        }
        target_specifiers.extend(source_specifiers);
      }
    }
    if let Some(items) = before_statements.remove(&item.span()) {
      original_with_insertions.extend(items);
    }
    if let Statement::ImportDeclaration(import) = &item
      && !is_type_only(import)
      && let Some(source) = import_source(import)
      && let Some(mut bare) = themes.shift_remove(source)
    {
      if let Statement::ImportDeclaration(bare) = &mut bare {
        bare.source = clone_keep(&import.source, allocator);
        bare.source.span = DUMMY_SP;
      }
      original_with_insertions.push(bare);
    }
    original_with_insertions.push(item);
    if let Some(items) = after_statements.remove(&original_span) {
      original_with_insertions.extend(items);
    }
  }
  if !before_statements.is_empty() || !after_statements.is_empty() || !augmented_imports.is_empty()
  {
    stylex_panic!("A generated insertion does not name an original program statement.");
  }
  unmatched_themes.extend(themes.into_values());
  let original = original_with_insertions;
  let body_with_after_imports = if after_imports.is_empty() {
    original
  } else {
    let directive_end = original
      .iter()
      .take_while(|item| is_string_statement(item))
      .count();
    let import_end = original
      .iter()
      .enumerate()
      .skip(directive_end)
      .find(|(_, item)| !matches!(item, Statement::ImportDeclaration(_)))
      .map(|(idx, _)| idx)
      .unwrap_or(original.len());
    let mut merged = Vec::with_capacity(original.len() + after_imports.len());
    let mut iter = original.into_iter();

    // `import_end` is an index into `original`, so the take never runs short.
    merged.extend(iter.by_ref().take(import_end));
    merged.extend(after_imports);
    merged.extend(iter);
    merged
  };

  let mut iter = body_with_after_imports.into_iter().peekable();
  let mut result: ArenaVec<'a, Statement<'a>> = ArenaVec::new_in(b);

  let leading_directive = iter.peek().is_some_and(is_string_statement);

  if leading_directive && let Some(directive) = iter.next() {
    result.push(directive);
  }

  result.extend(prepend_imports);
  result.extend(before_imports);
  result.extend(unmatched_themes);

  for item in iter {
    if !before_decl.is_empty() {
      let mut walk = RegisteredObjects {
        queued: &mut before_decl,
        placed: &mut result,
      };

      walk.visit_statement(&item);
    }

    result.push(item);
  }

  *module_body = result;
}

/// The keys the placement walk can find one call's styles by, in the order the walk should read them.
pub fn placement_keys(ast: &Expr<'_>, fallback_ast_hash: Option<u128>) -> Vec<u128> {
  placement_keys_for(ast, fallback_ast_hash, true)
}

/// [`placement_keys`], or no keys at all when `hash` is false -- for a caller that places nothing -- with the same warning either way.
fn placement_keys_for(ast: &Expr<'_>, fallback_ast_hash: Option<u128>, hash: bool) -> Vec<u128> {
  let mut keys = Vec::with_capacity(2);

  let placeable = matches!(
    normalize_expr(ast),
    Expr::ObjectExpression(_) | Expr::StringLiteral(_)
  );

  if hash {
    if placeable {
      keys.push(stable_hash_unspanned(ast));
    }

    keys.extend(fallback_ast_hash);
  }

  if !placeable && fallback_ast_hash.is_none() {
    warn!(
      "the rules of a call are not injected. It compiled to \"{}\", and the walk \
       that places an injection reads an object or a name",
      get_expr_node_kind(normalize_expr(ast))
    );
  }

  keys
}

/// The walk that finds the objects a module item holds and places the metadata queued for each of them in front of the item.
struct RegisteredObjects<'q, 'a> {
  /// The metadata still to place, keyed by the hash of the object it belongs to.
  queued: &'q mut FxHashMap<u128, Vec<Statement<'a>>>,
  /// The module body being written, which the metadata is appended to directly in front of the item the walk is reading.
  placed: &'q mut ArenaVec<'a, Statement<'a>>,
}

impl<'a> RegisteredObjects<'_, 'a> {
  /// Places the metadata queued for `expr`, and says whether there was any.
  fn place_metadata_of(&mut self, expr: &Expr<'a>) -> bool {
    match self.queued.remove(&stable_hash_unspanned(expr)) {
      Some(metadata) => {
        self.placed.extend(metadata);
        true
      },
      None => false,
    }
  }
}

impl<'a> Visit<'a> for RegisteredObjects<'_, 'a> {
  fn visit_expression(&mut self, expr: &Expr<'a>) {
    if self.queued.is_empty() {
      return;
    }

    match expr {
      Expr::StringLiteral(_) => {
        self.place_metadata_of(expr);
      },
      Expr::ObjectExpression(_) => {
        if !self.place_metadata_of(expr) {
          walk::walk_expression(self, expr);
        }
      },
      _ => walk::walk_expression(self, expr),
    }
  }

  /// Namespace bodies are below program level.
  fn visit_ts_module_block(&mut self, _: &TSModuleBlock<'a>) {}

  /// Functions, methods, constructors, getters and setters are all `Function`s in oxc.
  fn visit_function(&mut self, _: &Function<'a>, _: ScopeFlags) {}

  fn visit_arrow_function_expression(&mut self, _: &ArrowFunctionExpression<'a>) {}
}

/// `_inject2(<object>);`, an arena node owned by no tree.
fn inject_call_statement<'a>(
  b: &AstBuilder<'a>,
  inject_var_ident: &IdentifierReference<'a>,
  object: Expr<'a>,
) -> &'a Statement<'a> {
  let callee = Expr::Identifier(ArenaBox::new_in(
    clone_keep(inject_var_ident, b.allocator()),
    b,
  ));
  let call = create_call_expr(b, callee, vec![create_expr_or_spread(object)]);
  b.allocator()
    .alloc(Statement::ExpressionStatement(ArenaBox::new_in(
      stylex_oxc_ast::ast::ExpressionStatement::new(
        DUMMY_SP,
        Expr::CallExpression(ArenaBox::new_in(call, b)),
        b,
      ),
      b,
    )))
}

/// Builds an `_inject2({ ltr, priority, [rtl] })` statement for an atom style.
fn build_atom_inject_item<'a>(
  b: &AstBuilder<'a>,
  metadata: &MetaData,
  inject_var_ident: &IdentifierReference<'a>,
) -> &'a Statement<'a> {
  let priority = metadata.get_priority();
  let css_ltr = metadata.get_css();
  let css_rtl = metadata.get_css_rtl();

  let mut stylex_inject_args = vec![create_string_key_value_prop(b, "ltr", css_ltr)];
  if let Some(rtl) = css_rtl {
    stylex_inject_args.push(create_string_key_value_prop(b, "rtl", rtl));
  }
  stylex_inject_args.push(create_key_value_prop(
    b,
    "priority",
    create_number_expr(b, *priority),
  ));

  let stylex_inject_obj = create_object_expression(b, stylex_inject_args);

  inject_call_statement(b, inject_var_ident, stylex_inject_obj)
}

/// `import <source>` with `specifiers`, as SWC's `ImportDecl` with `raw: None`.
fn import_statement<'a>(
  b: &AstBuilder<'a>,
  specifiers: Vec<ImportSpecifier<'a>>,
  source: &str,
) -> Statement<'a> {
  Statement::ImportDeclaration(ArenaBox::new_in(
    ImportDecl::new(
      DUMMY_SP,
      Some(ArenaVec::from_iter_in(specifiers, b)),
      stylex_ast::ast::factories::create_string_lit(b, source),
      None,
      None,
      ImportOrExportKind::Value,
      b,
    ),
    b,
  ))
}

/// A binding of `ident`'s name and context.
fn binding_like<'a>(b: &AstBuilder<'a>, ident: &IdentifierReference<'a>) -> BindingIdentifier<'a> {
  stylex_oxc_ast::binding_from(b, ident)
}

fn add_inject_default_import_expression<'a>(
  b: &AstBuilder<'a>,
  ident: &IdentifierReference<'a>,
  inject_path: Option<&str>,
) -> &'a Statement<'a> {
  let specifier = ImportSpecifier::ImportDefaultSpecifier(ArenaBox::new_in(
    stylex_oxc_ast::ast::ImportDefaultSpecifier::new(DUMMY_SP, binding_like(b, ident), b),
    b,
  ));
  b.allocator().alloc(import_statement(
    b,
    vec![specifier],
    inject_path.unwrap_or(DEFAULT_INJECT_PATH),
  ))
}

/// `import '<path>'`. SWC's empty specifier list prints as a bare import; oxc spells that as no
/// specifier list at all.
pub fn add_import_expression<'a>(b: &AstBuilder<'a>, path: &str) -> Statement<'a> {
  Statement::ImportDeclaration(ArenaBox::new_in(
    ImportDecl::new(
      DUMMY_SP,
      None,
      stylex_ast::ast::factories::create_string_lit(b, path),
      None,
      None,
      ImportOrExportKind::Value,
      b,
    ),
    b,
  ))
}

fn add_inject_named_import_expression<'a>(
  b: &AstBuilder<'a>,
  ident: &IdentifierReference<'a>,
  imported_name: &str,
  source: &str,
) -> &'a Statement<'a> {
  let specifier = ImportSpecifier::ImportSpecifier(ArenaBox::new_in(
    stylex_oxc_ast::ast::ImportSpecifier::new(
      DUMMY_SP,
      ModuleExportName::IdentifierName(stylex_oxc_ast::ast::IdentifierName::new(
        DUMMY_SP,
        Ident::from_str_in(imported_name, b),
        b,
      )),
      binding_like(b, ident),
      ImportOrExportKind::Value,
      b,
    ),
    b,
  ));
  b.allocator()
    .alloc(import_statement(b, vec![specifier], source))
}

fn add_inject_var_decl_expression<'a>(
  b: &AstBuilder<'a>,
  decl_ident: &IdentifierReference<'a>,
  value_ident: &IdentifierReference<'a>,
) -> &'a Statement<'a> {
  let value = Expr::Identifier(ArenaBox::new_in(clone_keep(value_ident, b.allocator()), b));
  let declarator =
    stylex_ast::ast::factories::create_var_declarator(b, binding_like(b, decl_ident), value);
  b.allocator()
    .alloc(Statement::VariableDeclaration(ArenaBox::new_in(
      stylex_oxc_ast::ast::VariableDeclaration::new(
        DUMMY_SP,
        VariableDeclarationKind::Var,
        ArenaVec::from_iter_in([declarator], b),
        false,
        b,
      ),
      b,
    )))
}

/// Whether `filename` carries `allowed_suffix`, either at its end or in front of a module extension -- `vars.stylex` and `vars.stylex.js` both carry `.stylex`.
pub(crate) fn matches_file_suffix(allowed_suffix: &str, filename: &str) -> bool {
  if filename.ends_with(allowed_suffix) {
    return true;
  }

  EXTENSIONS.iter().any(|extension| {
    filename
      .strip_suffix(extension)
      .is_some_and(|stem| stem.ends_with(allowed_suffix))
  })
}

fn add_file_extension(imported_file_path: &str, source_file: &str) -> String {
  if EXTENSIONS
    .iter()
    .any(|ext| imported_file_path.ends_with(ext))
  {
    return imported_file_path.to_string();
  }

  let file_extension = Path::new(source_file)
    .extension()
    .and_then(std::ffi::OsStr::to_str)
    .unwrap_or_default();

  if file_extension.is_empty() {
    return imported_file_path.to_string();
  }

  [imported_file_path, ".", file_extension].concat()
}

fn file_path_resolver(
  relative_file_path: &str,
  source_file_path: &str,
  root_path: &str,
  aliases: &FxHashMap<String, Vec<String>>,
  root_dir: Option<&str>,
  package_json_seen: &mut FxHashMap<String, PackageJsonExtended>,
) -> anyhow::Result<String> {
  let resolved_path = resolve_file_path(
    relative_file_path,
    source_file_path,
    root_path,
    aliases,
    root_dir,
    package_json_seen,
  )?;

  Ok(resolved_path.display().to_string())
}

impl StateManager<'_> {
  /// The memo of CSS values already normalized.
  pub fn css_property_seen(&self) -> &FxHashMap<String, String> {
    &self.cache.css_property_seen
  }

  pub fn css_property_seen_mut(&mut self) -> &mut FxHashMap<String, String> {
    &mut self.cache.css_property_seen
  }
}

/// What a diagnostic asks of the traversal state.
/// What the diagnostics remember -- the resolved spans and the bindings their refusals are about -- is a [`DiagnosticMemo`], which this manager stores as a field and never reads.
impl<'a> DiagnosticState<'a> for StateManager<'a> {
  fn allocator(&self) -> &'a Allocator {
    self.allocator()
  }

  fn get_filename(&self) -> &str {
    extract_path(&self.plugin_pass.filename)
  }

  fn get_seen_module_source_code(&self) -> Option<(&'a Program<'a>, Option<&str>)> {
    self.module_source.get_seen_module_source_code()
  }

  fn set_seen_module_source_code(
    &mut self,
    module: &'a Program<'a>,
    source_file: Option<Arc<SourceFile>>,
  ) {
    self
      .module_source
      .set_seen_module_source_code(module, source_file);
  }

  fn key_span_index(&self) -> Option<&KeySpanIndex> {
    self.module_source.key_span_index()
  }

  fn input_source_text(&self) -> Option<&str> {
    self.input_source_file.as_ref().map(|file| &*file.src)
  }

  fn reads_source_from_disk(&self) -> bool {
    self.options.use_real_file_for_source
  }

  fn diagnostic_memo(&self) -> &DiagnosticMemo {
    &self.diagnostic_memo
  }

  fn diagnostic_memo_mut(&mut self) -> &mut DiagnosticMemo {
    &mut self.diagnostic_memo
  }
}

/// How far the native side can answer a `commonJS` theme import the way the Babel plugin's `filePathResolver` does.
enum NativeResolution {
  Resolved(String),
  /// The answer needs Node's module resolution (a package specifier, or a relative specifier with URL syntax): the host resolves the import.
  NeedsHost,
}

const RESOLVER_CODE_EXTENSIONS: [&str; 6] = [".js", ".ts", ".tsx", ".jsx", ".mjs", ".cjs"];

/// The Babel plugin's `getPossibleFilePaths`: the path as written, then the path without a code extension plus each code extension.
fn possible_file_paths(file_path: &str) -> Vec<String> {
  let extension = Path::new(file_path)
    .extension()
    .map(|ext| format!(".{}", ext.to_string_lossy()));
  let stem = match extension {
    Some(extension) if RESOLVER_CODE_EXTENSIONS.contains(&extension.as_str()) => {
      &file_path[..file_path.len() - extension.len()]
    },
    _ => file_path,
  };
  std::iter::once(file_path.to_owned())
    .chain(
      RESOLVER_CODE_EXTENSIONS
        .iter()
        .map(|extension| format!("{stem}{extension}")),
    )
    .collect()
}

/// The Babel plugin's `possibleAliasedPaths`.
fn possible_aliased_paths(
  import_path: &str,
  aliases: &FxHashMap<String, Vec<String>>,
) -> Vec<String> {
  let mut result = vec![import_path.to_owned()];
  for (alias, targets) in aliases {
    if let Some((before, after)) = alias.split_once('*') {
      if import_path.starts_with(before)
        && import_path.ends_with(after)
        && import_path.len() >= before.len() + after.len()
      {
        let replacement = &import_path[before.len()..import_path.len() - after.len()];
        result.extend(
          targets
            .iter()
            .map(|target| target.split('*').collect::<Vec<_>>().join(replacement)),
        );
      }
    } else if alias == import_path {
      result.extend(targets.iter().cloned());
    }
  }
  result
}

/// Whether Node could resolve `specifier` as a package from `source_file_path`: a `node_modules` directory above the file holds the package, or the nearest package.json names it (a self-reference), or it is a `#` import or a URL scheme.
fn package_may_resolve(specifier: &str, source_file_path: &str) -> bool {
  if specifier.starts_with('#') || specifier.contains(':') {
    return true;
  }
  let mut parts = specifier.split('/');
  let first = parts.next().unwrap_or_default();
  let name = if first.starts_with('@') {
    match parts.next() {
      Some(second) if first.len() > 1 && !second.is_empty() => format!("{first}/{second}"),

      _ => return false,
    }
  } else {
    first.to_owned()
  };
  if name.is_empty() || name.starts_with('.') {
    return false;
  }
  let mut directory = Path::new(source_file_path).parent();
  let mut nearest_manifest_read = false;
  while let Some(dir) = directory {
    if dir.join("node_modules").join(&name).exists() {
      return true;
    }
    if !nearest_manifest_read && let Ok(text) = std::fs::read_to_string(dir.join("package.json")) {
      nearest_manifest_read = true;
      let names_it = serde_json::from_str::<serde_json::Value>(&text)
        .ok()
        .and_then(|value| {
          value
            .get("name")
            .and_then(|v| v.as_str())
            .map(|v| v == name)
        })
        .unwrap_or(false);
      if names_it {
        return true;
      }
    }
    directory = dir.parent();
  }
  false
}

/// `std::fs::canonicalize` returns Windows verbatim paths (`\\?\C:\...`, `\\?\UNC\server\share\...`).
/// Node's `realpath` never does, so drop the prefix where the remainder is an ordinary drive or UNC path.
fn without_verbatim_prefix(path: std::path::PathBuf) -> std::path::PathBuf {
  if !cfg!(windows) {
    return path;
  }
  let text = path.to_string_lossy();
  if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
    return std::path::PathBuf::from(format!(r"\\{rest}"));
  }
  if let Some(rest) = text.strip_prefix(r"\\?\") {
    let bytes = rest.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
      return std::path::PathBuf::from(rest);
    }
  }
  path
}

/// The Babel plugin's `filePathResolver`, answered natively where it reads the file system and deferred to the host where it calls `moduleResolve` on a specifier the file system alone cannot answer.
fn native_common_js_resolution(
  import_path: &str,
  source_file_path: &str,
  aliases: &FxHashMap<String, Vec<String>>,
  root_dir: Option<&str>,
) -> NativeResolution {
  let source_dir = Path::new(source_file_path)
    .parent()
    .unwrap_or(Path::new(""));
  for candidate in possible_file_paths(import_path) {
    if candidate.starts_with('.') {
      if candidate.contains(['%', '#', '?']) {
        return NativeResolution::NeedsHost;
      }
      let path = source_dir.join(&candidate);
      if path.is_file() {
        // Node resolves a relative import to its real path.
        let real = std::fs::canonicalize(&path)
          .map(without_verbatim_prefix)
          .unwrap_or(path);
        return NativeResolution::Resolved(real.to_string_lossy().into_owned());
      }
      continue;
    }
    for possible in possible_aliased_paths(&candidate, aliases) {
      if let (Some(rest), Some(root_dir)) = (possible.strip_prefix("/ROOT/"), root_dir) {
        let real = Path::new(root_dir).join(rest);
        if let Some(found) = possible_file_paths(&real.to_string_lossy())
          .into_iter()
          .find(|path| Path::new(path).exists())
        {
          return NativeResolution::Resolved(found);
        }
        continue;
      }
      if Path::new(&possible).is_absolute() {
        if let Some(found) = possible_file_paths(&possible)
          .into_iter()
          .find(|path| Path::new(path).exists())
        {
          return NativeResolution::Resolved(found);
        }
        continue;
      }
      if package_may_resolve(&possible, source_file_path) {
        return NativeResolution::NeedsHost;
      }
    }
  }
  // The Babel plugin's verdict for the remaining candidates comes from `moduleResolve`, which the host runs.
  NativeResolution::NeedsHost
}

#[cfg(test)]
mod native_resolution_tests {
  use super::*;

  fn fixture(name: &str) -> std::path::PathBuf {
    let root = std::env::temp_dir().join(format!(
      "stylex-native-resolution-{}-{name}",
      std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("src/theme")).unwrap();
    std::fs::create_dir_all(root.join("node_modules/@scope/tokens")).unwrap();
    std::fs::write(root.join("src/theme/tokens.stylex.js"), "").unwrap();
    std::fs::write(root.join("src/theme/colors.stylex.ts"), "").unwrap();
    std::fs::write(root.join("src/app.js"), "").unwrap();
    root
  }

  fn aliases(root: &Path) -> FxHashMap<String, Vec<String>> {
    let mut aliases = FxHashMap::default();
    aliases.insert(
      "@/*".to_owned(),
      vec![root.join("src/*").to_string_lossy().into_owned()],
    );
    aliases
  }

  fn resolve(root: &Path, import: &str) -> String {
    let source = root.join("src/app.js");
    match native_common_js_resolution(import, &source.to_string_lossy(), &aliases(root), None) {
      NativeResolution::Resolved(path) => {
        let real_root = without_verbatim_prefix(std::fs::canonicalize(root).unwrap());
        path
          .strip_prefix(&*real_root.to_string_lossy())
          .or_else(|| path.strip_prefix(&*root.to_string_lossy()))
          .unwrap_or(&path)
          .replace(std::path::MAIN_SEPARATOR, "/")
      },
      NativeResolution::NeedsHost => "host".to_owned(),
    }
  }

  #[test]
  fn relative_and_alias_imports_resolve_natively_in_babels_candidate_order() {
    let root = fixture("order");
    assert_eq!(
      resolve(&root, "./theme/tokens.stylex"),
      "/src/theme/tokens.stylex.js"
    );
    // `.js` written, `.ts` on disk: the extension is swapped like the Babel plugin does.
    assert_eq!(
      resolve(&root, "./theme/colors.stylex.js"),
      "/src/theme/colors.stylex.ts"
    );
    assert_eq!(
      resolve(&root, "@/theme/tokens.stylex"),
      "/src/theme/tokens.stylex.js"
    );
    // A miss is the host's to confirm: `moduleResolve` answers it in Babel.
    assert_eq!(resolve(&root, "./theme/missing.stylex"), "host");
    assert_eq!(resolve(&root, "@/theme/missing.stylex"), "host");
  }

  #[test]
  fn package_and_url_specifiers_go_to_the_host() {
    let root = fixture("host");
    assert_eq!(resolve(&root, "@scope/tokens/tokens.stylex"), "host");
    assert_eq!(resolve(&root, "./theme/tokens%20x.stylex"), "host");
    assert_eq!(resolve(&root, "#theme/tokens.stylex"), "host");
    assert_eq!(resolve(&root, "unknown-pkg/tokens.stylex"), "host");
  }
}
