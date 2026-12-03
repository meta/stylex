use rustc_hash::FxHashMap;
use stylex_oxc_ast::{
  AstBuilder, Id, IdentLike,
  allocator::Allocator,
  ast::{
    CallExpression as CallExpr, Expression as Expr, Program, VariableDeclarator as VarDeclarator,
  },
  ctxt::is_dummy,
  span::Span,
  syntax::node::NodeId,
  visit::VisitMut,
};
use stylex_utils::collections::{FxIndexMap as IndexMap, FxIndexSet as IndexSet};

use stylex_ast::ast::{
  convertors::normalize_expr,
  views::{MemberProp, member_prop},
};
use stylex_enums::{
  property_validation_mode::PropertyValidationMode, style_resolution::StyleResolution,
  sx_prop_name_param::SxPropNameParam,
};
use stylex_oxc_ast::FileName;
use stylex_state::state_manager::StateManager;
use stylex_structures::{
  named_import_source::{ImportSources, RuntimeInjection},
  plugin_pass::PluginPass,
  stylex_env::EnvEntry,
  stylex_options::{ModuleResolution, StyleXOptionsParams},
};

pub(crate) mod sites;
pub(crate) mod stylex;
#[cfg(test)]
mod tests;
pub(crate) mod value_host;
mod visit_mut;

/// The StyleX pass over one program. It rewrites the program in place, in the arena the
/// program lives in, and logs what it rewrote in [`EmitLog`] so the emitter can splice only
/// those places into the authored text.
pub struct StyleXTransform<'a> {
  pub state: StateManager<'a>,
  /// Where the transform rewrote authored nodes, for a source-preserving
  /// emitter that splices only those places.
  pub emit_log: EmitLog,
  /// Starts of empty statements to keep: the `;`s a front end left where it
  /// blanked syntax (Flow types) so the next statement does not continue
  /// the previous one. They are authored text, not stray semicolons.
  pub kept_empty_statements: rustc_hash::FxHashSet<u32>,
  /// The `stylex.when` helpers, built once per transform (see `stylex_when_map`).
  pub(crate) when_map: std::cell::OnceCell<WhenMap<'a>>,
  /// The authored text the program's spans index. When set, the producer and
  /// consumer walks skip the statements and expressions that hold no StyleX
  /// site (`sites`).
  pub site_text: Option<&'a str>,
  /// While the producer and consumer walks run with `site_text`: the sorted
  /// positions a node must cover to be walked.
  pub(crate) sites: Option<sites::Sites>,
}

pub(crate) type WhenMap<'a> =
  std::sync::Arc<IndexMap<String, stylex_state::functions::StylexWhenFn<'a>>>;

/// The authored nodes a transform rewrote, by their original spans. An
/// emitter may rely on it only after checking that applying it to the
/// authored program reproduces the compiled one: it lists the rewrites the
/// transform knows it made, not every possible change.
///
/// A replaced expression is found in the compiled program by a tag the transform writes into
/// the new node's `node_id` cell ([`EmitLog::replaced`]). The parser numbers its nodes from 1
/// up and builders leave `NodeId::DUMMY` (0), so tags count down from `NodeId::MAX_INDEX` and
/// never meet a parsed node's id. A clone keeps the tag (`clone_in` copies `node_id`), so a
/// tagged node copied elsewhere is found twice; the emitter treats that as ambiguous.
#[derive(Debug, Default)]
pub struct EmitLog {
  /// Expressions replaced by a new node: the replaced node's span and the
  /// tag written into the new node.
  pub replaced_exprs: Vec<(Span, NodeId)>,
  /// Expressions changed in place (their span is kept); the compiled program
  /// holds the final node.
  pub modified_exprs: Vec<Span>,
  /// JSX opening elements whose attributes were rewritten in place.
  pub modified_jsx_openings: Vec<Span>,
  /// Authored nodes changed in ways the lists above do not describe (arguments rewritten in
  /// place, declarators or statements removed, imports augmented). The emitter compares the
  /// top-level statement holding each with its authored form; a statement no span here or
  /// above falls in is unchanged. SWC's emitter compared every statement instead.
  pub touched: Vec<Span>,
  /// Authored expressions the inline-atoms pass replaced. SWC's transform did not log these,
  /// so its emitter planned the statements holding them from the top (the general planner);
  /// the emitter does the same for them.
  pub unlogged: Vec<Span>,
  /// Authored statements the core removed from a nested statement list (a
  /// function body, a block, a namespace body), which the emitter removes too.
  pub removed_statements: Vec<Span>,
  /// Tags given out so far.
  tags: u32,
}

impl EmitLog {
  pub fn is_empty(&self) -> bool {
    self.replaced_exprs.is_empty()
      && self.modified_exprs.is_empty()
      && self.modified_jsx_openings.is_empty()
  }

  /// Whether `id` is a tag this log wrote (not a parsed node's id).
  pub fn is_tag(id: NodeId) -> bool {
    id != NodeId::DUMMY && id.index() > NodeId::MAX_INDEX - (1 << 24)
  }

  /// Records that the authored node at `span` changed in a way the other lists do not name.
  pub(crate) fn unlogged(&mut self, span: Span) {
    if !is_dummy(span) {
      self.unlogged.push(span);
    }
  }

  pub(crate) fn removed_statement(&mut self, span: Span) {
    if !is_dummy(span) {
      self.removed_statements.push(span);
    }
  }

  pub(crate) fn touch(&mut self, span: Span) {
    if !is_dummy(span) {
      self.touched.push(span);
    }
  }

  /// Records that the node at `span` was replaced by the node now in `slot`, tagging the new
  /// node so the emitter finds it in the compiled program.
  pub(crate) fn replaced(&mut self, span: Span, slot: &Expr<'_>) {
    if !is_dummy(span) {
      self.tags += 1;
      let tag = NodeId::new(NodeId::MAX_INDEX - self.tags as usize);
      slot.set_node_id(tag);
      self.replaced_exprs.push((span, tag));
    }
  }
}

/// Builder for constructing test transforms with the `With` pattern.
///
/// # Examples
/// ```ignore
/// // Default test with runtime injection:
/// StyleXTransform::test(tr.comments.clone()).with_runtime_injection().into_pass()
///
/// // With custom options:
/// StyleXTransform::test(tr.comments.clone()).with_options(&mut cfg).into_pass()
///
/// // With custom PluginPass and options:
/// StyleXTransform::test(tr.comments.clone())
///     .with_pass(pass)
///     .with_options(&mut cfg)
///     .with_runtime_injection()
///     .into_pass()
/// ```
#[must_use = "builder; call .build() or .into_pass() to finalize the transform"]
pub struct StyleXTransformBuilder {
  plugin_pass: PluginPass,
  config: Option<StyleXOptionsParams>,
  runtime_injection: bool,
}

impl StyleXTransformBuilder {
  pub fn with_pass(mut self, pass: PluginPass) -> Self {
    self.plugin_pass = pass;
    self
  }

  pub fn with_filename(mut self, filename: FileName) -> Self {
    self.plugin_pass.filename = filename;
    self
  }

  pub fn with_cwd(mut self, cwd: impl Into<std::path::PathBuf>) -> Self {
    self.plugin_pass.cwd = Some(cwd.into());
    self
  }

  pub fn with_options(mut self, config: &mut StyleXOptionsParams) -> Self {
    self.config = Some(config.clone());
    self
  }

  pub fn with_runtime_injection(mut self) -> Self {
    self.runtime_injection = true;
    self
  }

  fn ensure_config(&mut self) -> &mut StyleXOptionsParams {
    self.config.get_or_insert_with(StyleXOptionsParams::default)
  }

  pub fn with_style_resolution(mut self, val: StyleResolution) -> Self {
    self.ensure_config().style_resolution = Some(val);
    self
  }

  pub fn with_dev(mut self, val: bool) -> Self {
    self.ensure_config().dev = Some(val);
    self
  }

  pub fn with_test(mut self, val: bool) -> Self {
    self.ensure_config().test = Some(val);
    self
  }

  pub fn with_debug(mut self, val: bool) -> Self {
    self.ensure_config().debug = Some(val);
    self
  }

  pub fn with_enable_dev_class_names(mut self, val: bool) -> Self {
    self.ensure_config().enable_dev_class_names = Some(val);
    self
  }

  pub fn with_enable_debug_data_prop(mut self, val: bool) -> Self {
    self.ensure_config().enable_debug_data_prop = Some(val);
    self
  }

  pub fn with_class_name_prefix(mut self, val: impl Into<String>) -> Self {
    self.ensure_config().class_name_prefix = Some(val.into());
    self
  }

  pub fn with_unstable_module_resolution(mut self, val: ModuleResolution) -> Self {
    self.ensure_config().unstable_module_resolution = Some(val);
    self
  }

  pub fn with_treeshake_compensation(mut self, val: bool) -> Self {
    self.ensure_config().treeshake_compensation = Some(val);
    self
  }

  pub fn with_enable_logical_styles_polyfill(mut self, val: bool) -> Self {
    self.ensure_config().enable_logical_styles_polyfill = Some(val);
    self
  }

  pub fn with_enable_legacy_value_flipping(mut self, val: bool) -> Self {
    self.ensure_config().enable_legacy_value_flipping = Some(val);
    self
  }

  pub fn with_enable_font_size_px_to_rem(mut self, val: bool) -> Self {
    self.ensure_config().enable_font_size_px_to_rem = Some(val);
    self
  }

  pub fn with_enable_inlined_conditional_merge(mut self, val: bool) -> Self {
    self.ensure_config().enable_inlined_conditional_merge = Some(val);
    self
  }

  pub fn with_enable_media_query_order(mut self, val: bool) -> Self {
    self.ensure_config().enable_media_query_order = Some(val);
    self
  }

  pub fn with_enable_minified_keys(mut self, val: bool) -> Self {
    self.ensure_config().enable_minified_keys = Some(val);
    self
  }

  pub fn with_inject_stylex_side_effects(mut self, val: bool) -> Self {
    self.ensure_config().inject_stylex_side_effects = Some(val);
    self
  }

  pub fn with_property_validation_mode(mut self, val: PropertyValidationMode) -> Self {
    self.ensure_config().property_validation_mode = Some(val);
    self
  }

  pub fn with_import_sources(mut self, val: Vec<ImportSources>) -> Self {
    self.ensure_config().import_sources = Some(val);
    self
  }

  pub fn with_aliases(mut self, val: FxHashMap<String, Vec<String>>) -> Self {
    self.ensure_config().aliases = Some(val);
    self
  }

  pub fn with_env(mut self, val: indexmap::IndexMap<String, EnvEntry>) -> Self {
    self.ensure_config().env = Some(val);
    self
  }

  pub fn with_sx_prop_name(mut self, val: SxPropNameParam) -> Self {
    self.ensure_config().sx_prop_name = Some(val);
    self
  }

  /// Builds the transform over `allocator`, the arena the program it runs on lives in.
  pub fn build<'a>(self, allocator: &'a Allocator) -> StyleXTransform<'a> {
    let had_config = self.config.is_some();
    let mut config = self.config.unwrap_or_default();

    if self.runtime_injection {
      config.runtime_injection = Some(RuntimeInjection::Boolean(true));
      config.treeshake_compensation = Some(true);
    }

    // Apply Haste as the test default only when the caller set no options.
    if !had_config && config.unstable_module_resolution.is_none() {
      config.unstable_module_resolution = Some(ModuleResolution::haste(None));
    }

    let stylex_imports = fill_stylex_imports_from_params(&config);

    let mut state = StateManager::new(allocator, config.into());

    state.options.import_sources = stylex_imports.into_iter().collect();
    state.set_plugin_pass(self.plugin_pass);

    StyleXTransform {
      state,
      emit_log: EmitLog::default(),
      kept_empty_statements: Default::default(),
      when_map: std::cell::OnceCell::new(),
      site_text: None,
      sites: None,
    }
  }
}

impl<'a> StyleXTransform<'a> {
  pub fn new(
    allocator: &'a Allocator,
    plugin_pass: PluginPass,
    config: &mut StyleXOptionsParams,
  ) -> Self {
    let stylex_imports = fill_stylex_imports_from_params(config);

    let mut state = StateManager::new(allocator, config.clone().into());

    state.options.import_sources = stylex_imports.into_iter().collect();

    state.set_plugin_pass(plugin_pass);

    StyleXTransform {
      state,
      emit_log: EmitLog::default(),
      kept_empty_statements: Default::default(),
      when_map: std::cell::OnceCell::new(),
      site_text: None,
      sites: None,
    }
  }

  /// [`StyleXTransform::new`] taking the parameters by value.
  pub fn with_params(
    allocator: &'a Allocator,
    plugin_pass: PluginPass,
    config: StyleXOptionsParams,
  ) -> Self {
    let stylex_imports = fill_stylex_imports_from_params(&config);

    let mut state = StateManager::new(allocator, config.into());

    state.options.import_sources = stylex_imports.into_iter().collect();

    state.set_plugin_pass(plugin_pass);

    StyleXTransform {
      state,
      emit_log: EmitLog::default(),
      kept_empty_statements: Default::default(),
      when_map: std::cell::OnceCell::new(),
      site_text: None,
      sites: None,
    }
  }

  /// A builder over the transform's arena. Builders are a pointer to the arena, so one is made
  /// where needed instead of borrowing the state's.
  #[inline]
  pub(crate) fn ast(&self) -> AstBuilder<'a> {
    AstBuilder::new(self.state.allocator())
  }

  /// The call as an expression of its own, for error frames (SWC's `Expr::Call(call.clone())`).
  pub(crate) fn call_as_expr(&self, call: &CallExpr<'a>) -> Expr<'a> {
    let allocator = self.state.allocator();
    Expr::CallExpression(stylex_oxc_ast::allocator::Box::new_in(
      stylex_oxc_ast::clone_keep(call, allocator),
      &allocator,
    ))
  }

  /// Runs the transform over `program`. Identifiers must carry their binding contexts (the
  /// front end's binder writes them; see `stylex_oxc_ast::ctxt`).
  pub fn transform_program(&mut self, program: &mut Program<'a>) {
    self.visit_program(program);
  }

  /// Start building a test transform using the builder / `With` pattern.
  pub fn test() -> StyleXTransformBuilder {
    StyleXTransformBuilder {
      plugin_pass: PluginPass::default(),
      config: None,
      runtime_injection: false,
    }
  }

  pub(crate) fn process_declaration(
    &mut self,
    call_expr: &CallExpr<'a>,
  ) -> Option<(Id<'a>, String)> {
    // Look through parentheses: `(stylex.create)({…})` names the same function.
    match normalize_expr(&call_expr.callee) {
      Expr::Identifier(ident) if self.state.is_stylex_binding_for_current_cycle(&**ident) => {
        return Some((ident.to_id(), ident.name.to_string()));
      },
      Expr::StaticMemberExpression(_)
      | Expr::ComputedMemberExpression(_)
      | Expr::PrivateFieldExpression(_) => {
        let member = normalize_expr(&call_expr.callee)
          .as_member_expression()
          .expect("a member expression");
        if let (Expr::Identifier(obj_ident), MemberProp::Ident(prop_ident)) =
          (normalize_expr(member.object()), member_prop(member))
          && self.state.is_stylex_binding_for_current_cycle(&**obj_ident)
        {
          return Some((obj_ident.to_id(), prop_ident.name.to_string()));
        }
      },
      _ => {},
    }

    None
  }

  pub(crate) fn transform_call_expression(&mut self, expr: &mut Expr<'a>) -> Option<Expr<'a>> {
    if let Expr::CallExpression(ex) = expr {
      let declaration = self.process_declaration(ex);

      if declaration.is_some() {
        return self.transform_stylex_fns(ex);
      }
    }

    None
  }

  pub(crate) fn get_call_var_name(
    &mut self,
    call: &CallExpr<'a>,
  ) -> (Option<String>, Option<&'a VarDeclarator<'a>>) {
    let parent_var_decl = self.state.find_call_declaration(call);
    let var_name = parent_var_decl
      .and_then(|declarator| declarator.id.get_binding_identifier())
      .map(|ident| ident.name.to_string());

    (var_name, parent_var_decl)
  }

  /// [`Self::get_call_var_name`] for `create`, with the call's key supplied by the caller.
  /// `with_init` false gives the declarator without its initializer, as the style var it
  /// records must not hold the uncompiled style object.
  pub(crate) fn create_call_var_name_keyed(
    &mut self,
    call: &CallExpr<'a>,
    call_key: impl FnOnce() -> u128,
    with_init: bool,
  ) -> (Option<String>, Option<&'a VarDeclarator<'a>>) {
    let allocator = self.state.allocator();
    let parent_var_decl =
      self
        .state
        .find_call_declaration_keyed(call, call_key)
        .map(|declarator| match with_init {
          true => declarator,
          false => &*allocator.alloc(VarDeclarator::new(
            declarator.span,
            stylex_oxc_ast::clone_keep(&declarator.id, allocator),
            stylex_oxc_ast::clone_keep(&declarator.type_annotation, allocator),
            None,
            declarator.definite,
            self.state.builder(),
          )),
        });
    let var_name = parent_var_decl
      .and_then(|declarator| declarator.id.get_binding_identifier())
      .map(|ident| ident.name.to_string());

    (var_name, parent_var_decl)
  }

  /// Name of the variable bound by the declarator that `call` initialises.
  pub(crate) fn call_var_name(&self, call: &CallExpr<'a>) -> Option<String> {
    self
      .state
      .find_call_declaration(call)
      .and_then(|declarator| declarator.id.get_binding_identifier())
      .map(|ident| ident.name.to_string())
  }
}

/// Default import sources in order: `@stylexjs/stylex`, then `stylex`. Configured sources
/// appended later start at index 2, where the `sx` runtime binding looks them up.
fn fill_stylex_imports_default() -> IndexSet<ImportSources> {
  let mut stylex_imports = IndexSet::default();
  stylex_imports.insert(ImportSources::Regular("@stylexjs/stylex".to_string()));
  stylex_imports.insert(ImportSources::Regular("stylex".to_string()));
  stylex_imports
}

fn fill_stylex_imports_from_params(config: &StyleXOptionsParams) -> IndexSet<ImportSources> {
  let mut stylex_imports = fill_stylex_imports_default();

  if let Some(ref extends) = config.import_sources {
    stylex_imports.extend(extends.clone());
  }

  stylex_imports
}
