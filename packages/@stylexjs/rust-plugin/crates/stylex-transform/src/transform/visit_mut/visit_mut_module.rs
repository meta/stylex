use stylex_ast::ast::convertors::convert_atom_to_string;
use stylex_oxc_ast::{
  Id, IdentLike,
  ast::{
    ArrayAssignmentTarget, ArrowFunctionExpression, AssignmentExpression, AssignmentTarget,
    AssignmentTargetMaybeDefault, AssignmentTargetProperty, BindingIdentifier, BindingPattern,
    BlockStatement, BreakStatement, CallExpression, CatchClause, ChainElement, Class, ClassType,
    ContinueStatement, Declaration, ExportAllDeclaration, ExportDefaultDeclaration,
    ExportDefaultDeclarationKind, ExportSpecifier, Expression, ForInStatement, ForOfStatement,
    ForStatementLeft, FormalParameter, FormalParameters, Function, FunctionBody, FunctionType,
    IdentifierReference, ImportDeclaration, JSXElementName, JSXMemberExpressionObject,
    LabeledStatement, MemberExpression, ModuleExportName, ObjectAssignmentTarget, Program,
    PropertyKey, SimpleAssignmentTarget, Statement, StaticBlock, TSEnumDeclaration, TSEnumMember,
    TSEnumMemberName, TSImportEqualsDeclaration, TSImportTypeQualifier, TSIndexSignatureName,
    TSInterfaceDeclaration, TSMethodSignature, TSNamespaceDeclaration, TSPropertySignature,
    TSTypeAliasDeclaration, TSTypeParameter, TSTypePredicate, TSTypePredicateName, UnaryExpression,
    UnaryOperator, UpdateExpression, VariableDeclaration, VariableDeclarationKind,
    VariableDeclarator,
  },
  span::Span,
  syntax::scope::ScopeFlags,
  visit::{Visit, walk},
};
use stylex_state::state_writers::{fill_call_positions_skipping, fill_top_level_expressions};

use stylex_state_index::key_span_index::ModuleBase;

use crate::{
  StyleXTransform,
  shared::utils::live_declarations::{
    build_decl_use_graph, compute_live_set, mark_style_vars_to_keep,
  },
};
use rustc_hash::{FxHashMap, FxHashSet};
use stylex_ast::ast::{
  imports::local_binding_of,
  views::{MemberProp, member_prop},
};
use stylex_constants::constants::common::{MUTATING_ARRAY_METHODS, MUTATING_OBJECT_METHODS};
use stylex_enums::core::TransformationCycle;
use stylex_state::state_manager::{
  BindingWrites, OpaqueDeclarationFault, OpaqueDeclarationKind, flush_pending_insertions,
};

/// Span covering the whole source, used for the module-level scope frame.
const MODULE_SCOPE_SPAN: Span = Span::new(0, u32::MAX);

/// Kind of lexical scope on the [`ModuleBindingsCollector`] stack. `var` hoists to the nearest
/// `Function` scope; all other bindings go to the innermost scope.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ScopeKind {
  Function,
  Block,
}

/// Which write set a recorded write belongs in; kept apart so the evaluator probes them in
/// the upstream order (`constantViolations`, then `isMutated`).
#[derive(Clone, Copy, PartialEq, Eq)]
enum WriteKind {
  /// The binding gets a new value (assignment, update, destructuring or loop target).
  Reassignment,
  /// The referenced value changes one member hop away (`obj.x = 1`, `arr.push(…)`), matching
  /// upstream `isMutated`.
  Mutation,
  /// A mutation more than one hop away (`obj.a.b = 1`), which upstream ignores; see
  /// `StateManager::has_deep_binding_mutation`.
  DeepMutation,
}

/// The write kind after one more member hop: the first makes a [`WriteKind::Mutation`],
/// later ones a [`WriteKind::DeepMutation`] (beyond what upstream `isMutated` sees).
fn crossed_a_member_hop(kind: WriteKind) -> WriteKind {
  match kind {
    WriteKind::Reassignment => WriteKind::Mutation,
    WriteKind::Mutation | WriteKind::DeepMutation => WriteKind::DeepMutation,
  }
}

/// A lexical scope identified by its span; a binding shadows an `sx` site whose span its
/// scope encloses.
#[derive(Clone, Copy)]
struct ScopeFrame {
  span: Span,
  kind: ScopeKind,
}

/// Read-only pre-scan at the start of `Discover`: import sources, bound names, scope spans of
/// non-import bindings, and binding writes for static evaluation (SWC has no scope chain).
/// Only calls with a known receiver add argument-to-parameter write edges.
#[derive(Clone)]
enum KnownCallee<'a> {
  Binding(Id<'a>),
  Parameters(Vec<Option<Id<'a>>>),
}
struct KnownCall<'a> {
  callee: KnownCallee<'a>,
  arguments: Vec<Option<Id<'a>>>,
  array_receiver: Option<Id<'a>>,
}

struct ModuleBindingsCollector<'a> {
  collect_sx_bindings: bool,
  import_sources: Vec<String>,
  bound_names: FxHashSet<String>,
  /// Every **declared binding**, keyed by its `Id`; collected in every mode, unlike
  /// [`Self::bound_names`].
  declared_bindings: FxHashSet<Id<'a>>,
  /// Source faults for bindings whose declaration is not value-folded.
  opaque_declaration_faults: FxHashMap<Id<'a>, OpaqueDeclarationFault>,
  /// Scope spans of each non-import binding name (see [`StateManager::is_locally_rebound_at`]).
  local_rebinding_scopes: FxHashMap<String, Vec<Span>>,
  /// Bindings rebound anywhere. See [`StateManager::binding_reassignments`].
  binding_reassignments: FxHashSet<Id<'a>>,
  /// Bindings whose value is mutated in place. See [`StateManager::binding_mutations`].
  binding_mutations: FxHashSet<Id<'a>>,
  /// Bindings mutated deeper than upstream checks. See
  /// [`StateManager::binding_deep_mutations`].
  binding_deep_mutations: FxHashSet<Id<'a>>,
  binding_aliases: FxHashMap<Id<'a>, FxHashSet<Id<'a>>>,
  array_aliases: FxHashMap<Id<'a>, FxHashSet<Id<'a>>>,
  array_bindings: FxHashSet<Id<'a>>,
  functions: FxHashMap<Id<'a>, Vec<Option<Id<'a>>>>,
  known_calls: Vec<KnownCall<'a>>,
  iterations: Vec<(Vec<Id<'a>>, Id<'a>)>,
  /// Stack of enclosing lexical scopes, outermost (module) first.
  scope_stack: Vec<ScopeFrame>,
  /// Kind of the variable declaration being visited, to hoist `var` bindings to the function
  /// scope. A `using` declaration leaves it as it was (it was its own node in SWC).
  current_var_kind: Option<VariableDeclarationKind>,
}

impl<'a> ModuleBindingsCollector<'a> {
  /// Pattern bindings only; initializer/default expressions take the normal discovery path.
  fn record_opaque_pattern(&mut self, pattern: &BindingPattern<'a>, fault: OpaqueDeclarationFault) {
    struct PatternFaults<'f, 'a> {
      faults: &'f mut FxHashMap<Id<'a>, OpaqueDeclarationFault>,
      fault: OpaqueDeclarationFault,
    }
    impl<'a> Visit<'a> for PatternFaults<'_, 'a> {
      fn visit_binding_identifier(&mut self, binding: &BindingIdentifier<'a>) {
        self.faults.entry(binding.to_id()).or_insert(self.fault);
      }
      fn visit_expression(&mut self, _: &Expression<'a>) {}
      fn visit_ts_type(&mut self, _: &stylex_oxc_ast::ast::TSType<'a>) {}
    }
    PatternFaults {
      faults: &mut self.opaque_declaration_faults,
      fault,
    }
    .visit_binding_pattern(pattern);
  }

  fn record_parameter_fault(&mut self, parameter: &FormalParameter<'a>) {
    // SWC's `Pat::Ident`: a bare name, without a default (`a = 1` was `Pat::Assign`).
    if parameter.initializer.is_none()
      && let BindingPattern::BindingIdentifier(binding) = &parameter.pattern
    {
      self
        .opaque_declaration_faults
        .entry(binding.to_id())
        .or_insert(OpaqueDeclarationFault {
          kind: OpaqueDeclarationKind::Identifier,
          span: binding.span,
        });
    }
  }

  fn record_parameter_faults(&mut self, parameters: &FormalParameters<'a>) {
    for parameter in &parameters.items {
      self.record_parameter_fault(parameter);
    }
  }

  /// Moves the binding sets out, matching collector fields to state fields in one place.
  fn take_binding_writes(&mut self) -> BindingWrites<'a> {
    fn propagate<'a>(
      writes: &mut FxHashSet<Id<'a>>,
      aliases: &FxHashMap<Id<'a>, FxHashSet<Id<'a>>>,
    ) {
      let mut work = writes.iter().copied().collect::<Vec<_>>();
      while let Some(id) = work.pop() {
        if let Some(links) = aliases.get(&id) {
          for link in links {
            if writes.insert(*link) {
              work.push(*link);
            }
          }
        }
      }
    }
    // Resolve forward named callees after discovery. Edges carry only object writes from
    // parameters to concrete arguments; rebinding a parameter never mutates the caller's object.
    propagate(&mut self.array_bindings, &self.array_aliases);
    for (parameters, receiver) in &self.iterations {
      if self.array_bindings.contains(receiver) {
        for parameter in parameters {
          self
            .binding_aliases
            .entry(*parameter)
            .or_default()
            .insert(*receiver);
        }
      }
    }
    for call in &self.known_calls {
      if call
        .array_receiver
        .as_ref()
        .is_some_and(|receiver| !self.array_bindings.contains(receiver))
      {
        continue;
      }
      let parameters = match &call.callee {
        KnownCallee::Parameters(parameters) => Some(parameters),
        KnownCallee::Binding(id) => {
          let mut visited = FxHashSet::default();
          let mut work = vec![*id];
          let mut found = None;
          while let Some(id) = work.pop() {
            if !visited.insert(id) {
              continue;
            }
            if let Some(parameters) = self.functions.get(&id) {
              found = Some(parameters);
              break;
            }
            if let Some(aliases) = self.array_aliases.get(&id) {
              work.extend(aliases.iter().copied());
            }
          }
          found
        },
      };
      if let Some(parameters) = parameters {
        for (parameter, argument) in parameters.iter().zip(&call.arguments) {
          if let (Some(parameter), Some(argument)) = (parameter, argument) {
            self
              .binding_aliases
              .entry(*parameter)
              .or_default()
              .insert(*argument);
          }
        }
      }
    }
    // Object writes affect every alias of the object; reassigning an alias does not.
    propagate(&mut self.binding_mutations, &self.binding_aliases);
    propagate(&mut self.binding_deep_mutations, &self.binding_aliases);
    BindingWrites {
      reassignments: std::mem::take(&mut self.binding_reassignments),
      mutations: std::mem::take(&mut self.binding_mutations),
      deep_mutations: std::mem::take(&mut self.binding_deep_mutations),
      declared: std::mem::take(&mut self.declared_bindings),
    }
  }

  /// Collects both the `sx` runtime-binding inputs and the evaluator's inputs.
  fn for_sx() -> Self {
    Self::new(true)
  }

  /// Collects only the evaluator's inputs; used when the `sx` prop is disabled.
  fn writes_only() -> Self {
    Self::new(false)
  }

  fn new(collect_sx_bindings: bool) -> Self {
    Self {
      collect_sx_bindings,
      import_sources: Vec::new(),
      bound_names: FxHashSet::default(),
      declared_bindings: FxHashSet::default(),
      opaque_declaration_faults: FxHashMap::default(),
      local_rebinding_scopes: FxHashMap::default(),
      binding_reassignments: FxHashSet::default(),
      binding_mutations: FxHashSet::default(),
      binding_deep_mutations: FxHashSet::default(),
      binding_aliases: FxHashMap::default(),
      array_aliases: FxHashMap::default(),
      array_bindings: FxHashSet::default(),
      functions: FxHashMap::default(),
      known_calls: Vec::new(),
      iterations: Vec::new(),
      scope_stack: vec![ScopeFrame {
        span: MODULE_SCOPE_SPAN,
        kind: ScopeKind::Function,
      }],
      current_var_kind: None,
    }
  }

  /// Span of the innermost function scope (where `var` hoists), else the module scope.
  fn nearest_function_scope(&self) -> Span {
    self
      .scope_stack
      .iter()
      .rev()
      .find(|frame| frame.kind == ScopeKind::Function)
      .map(|frame| frame.span)
      .unwrap_or(MODULE_SCOPE_SPAN)
  }

  /// Span of the innermost enclosing scope.
  fn innermost_scope(&self) -> Span {
    self
      .scope_stack
      .last()
      .map(|frame| frame.span)
      .unwrap_or(MODULE_SCOPE_SPAN)
  }

  fn in_scope(&mut self, span: Span, kind: ScopeKind, work: impl FnOnce(&mut Self)) {
    self.scope_stack.push(ScopeFrame { span, kind });
    work(self);
    self.scope_stack.pop();
  }

  /// Record a non-import binding: always in `bindings`; in `bound_names` and
  /// `local_rebinding_scopes` (function scope if `hoisted`, else innermost) only for `sx`.
  fn add_local_binding(&mut self, ident: &impl IdentLike<'a>, hoisted: bool) {
    self.declared_bindings.insert(ident.to_id());
    let name = ident.sym();
    self.bound_name(name.as_str());

    if !self.collect_sx_bindings {
      return;
    }

    let scope = if hoisted {
      self.nearest_function_scope()
    } else {
      self.innermost_scope()
    };
    // A module-scope declaration can't shadow a module-level `stylex` binding: it either is
    // that binding (a top-level `require`) or would be a redeclaration error.
    if scope == MODULE_SCOPE_SPAN {
      return;
    }
    // The name is copied only the first time it is bound in a scope of its own.
    match self.local_rebinding_scopes.get_mut(name.as_str()) {
      Some(scopes) => scopes.push(scope),
      None => {
        self
          .local_rebinding_scopes
          .insert(name.as_str().to_owned(), vec![scope]);
      },
    }
  }

  /// Adds `name` to [`Self::bound_names`], allocating only for a new name.
  fn bound_name(&mut self, name: &str) {
    if !self.bound_names.contains(name) {
      self.bound_names.insert(name.to_owned());
    }
  }

  /// SWC's `visit_binding_ident`: a binding the walk meets in a pattern.
  fn binding_ident(&mut self, ident: &impl IdentLike<'a>) {
    let hoisted = self.current_var_kind == Some(VariableDeclarationKind::Var);
    self.add_local_binding(ident, hoisted);
  }

  /// SWC's `visit_ident` for a name that is not a binding pattern there (type and declaration
  /// names SWC held as a plain `Ident`, export specifier names, JSX element names).
  fn ident_name(&mut self, name: &str) {
    self.bound_name(name);
  }

  /// Record a write to `ident`'s binding (rebinding or mutation); either makes the initializer
  /// unsafe to inline. Known unsoundness: escapes into calls (`mutate(a)`) are not recorded.
  fn add_binding_write(&mut self, ident: &IdentifierReference<'a>, kind: WriteKind) {
    let target = match kind {
      WriteKind::Reassignment => &mut self.binding_reassignments,
      WriteKind::Mutation => &mut self.binding_mutations,
      WriteKind::DeepMutation => &mut self.binding_deep_mutations,
    };

    target.insert(ident.to_id());
  }

  /// Record a write through a target expression: a bare name writes with `kind`; a member chain
  /// mutates its root object. Looks through parens, optional chains and TS wrappers; stops at
  /// call results, `this`, `super` and literals. The single entry point for every write shape.
  fn add_target_root_write(&mut self, expression: &Expression<'a>, kind: WriteKind) {
    let mut current = expression;
    let mut kind = kind;

    loop {
      match current {
        Expression::Identifier(ident) => {
          self.add_binding_write(ident, kind);
          return;
        },
        Expression::StaticMemberExpression(_)
        | Expression::ComputedMemberExpression(_)
        | Expression::PrivateFieldExpression(_) => {
          let Some(inner) = plain_member(current) else {
            return;
          };
          kind = crossed_a_member_hop(kind);
          current = inner.object();
        },
        Expression::ParenthesizedExpression(paren) => current = &paren.expression,
        Expression::ChainExpression(chain) => match chain_member(&chain.expression) {
          Some(inner) => {
            kind = crossed_a_member_hop(kind);
            current = inner.object();
          },
          // `f()?.x = 1` writes into a call result, which owns no binding.
          None => return,
        },
        Expression::TSNonNullExpression(non_null) => current = &non_null.expression,
        Expression::TSAsExpression(ts_as) => current = &ts_as.expression,
        Expression::TSSatisfiesExpression(satisfies) => current = &satisfies.expression,
        Expression::TSTypeAssertion(assertion) => current = &assertion.expression,
        Expression::TSInstantiationExpression(instantiation) => current = &instantiation.expression,
        _ => return,
      }
    }
  }

  /// Record a member write (`obj.x = 1`, `delete obj.x`) against the chain's root binding.
  fn add_member_root_write(&mut self, member_expression: &MemberExpression<'a>) {
    self.add_target_root_write(member_expression.object(), WriteKind::Mutation);
  }

  /// Record writes from an assignment or `for-in`/`for-of` pattern: names rebind; member
  /// targets (`({ x: obj.x } = …)`) mutate their root object.
  fn add_pattern_writes(&mut self, target: &AssignmentTarget<'a>) {
    match target {
      AssignmentTarget::AssignmentTargetIdentifier(ident) => {
        self.add_binding_write(ident, WriteKind::Reassignment)
      },
      AssignmentTarget::ArrayAssignmentTarget(array_pattern) => {
        self.add_array_pattern_writes(array_pattern)
      },
      AssignmentTarget::ObjectAssignmentTarget(object_pattern) => {
        self.add_object_pattern_writes(object_pattern)
      },
      _ => {
        // Look through wrappers: `[(o.x)]` and `[o!.x]` are `[o.x]`.
        if let Some(member_expression) = simple_target_member(target.to_simple_assignment_target())
        {
          self.add_member_root_write(member_expression);
        }
      },
    }
  }

  fn add_maybe_default_writes(&mut self, target: &AssignmentTargetMaybeDefault<'a>) {
    match target {
      AssignmentTargetMaybeDefault::AssignmentTargetWithDefault(with_default) => {
        self.add_pattern_writes(&with_default.binding)
      },
      _ => self.add_pattern_writes(target.to_assignment_target()),
    }
  }

  /// `[a, obj.x, ...rest] = …`.
  fn add_array_pattern_writes(&mut self, array_pattern: &ArrayAssignmentTarget<'a>) {
    for element in array_pattern.elements.iter().flatten() {
      self.add_maybe_default_writes(element);
    }
    if let Some(rest) = &array_pattern.rest {
      self.add_pattern_writes(&rest.target);
    }
  }

  /// `{ a, b: obj.x, c = 1, ...rest } = …`.
  fn add_object_pattern_writes(&mut self, object_pattern: &ObjectAssignmentTarget<'a>) {
    for property in &object_pattern.properties {
      match property {
        AssignmentTargetProperty::AssignmentTargetPropertyProperty(key_value) => {
          self.add_maybe_default_writes(&key_value.binding)
        },
        AssignmentTargetProperty::AssignmentTargetPropertyIdentifier(assign) => {
          self.add_binding_write(&assign.binding, WriteKind::Reassignment)
        },
      }
    }
    if let Some(rest) = &object_pattern.rest {
      self.add_pattern_writes(&rest.target);
    }
  }

  /// Record the write performed by a simple assignment target via
  /// [`Self::add_target_root_write`].
  fn add_simple_target_write(&mut self, target: &SimpleAssignmentTarget<'a>) {
    match target {
      SimpleAssignmentTarget::AssignmentTargetIdentifier(ident) => {
        self.add_binding_write(ident, WriteKind::Reassignment)
      },
      SimpleAssignmentTarget::TSAsExpression(ts_as) => {
        self.add_target_root_write(&ts_as.expression, WriteKind::Reassignment)
      },
      SimpleAssignmentTarget::TSSatisfiesExpression(satisfies) => {
        self.add_target_root_write(&satisfies.expression, WriteKind::Reassignment)
      },
      SimpleAssignmentTarget::TSNonNullExpression(non_null) => {
        self.add_target_root_write(&non_null.expression, WriteKind::Reassignment)
      },
      SimpleAssignmentTarget::TSTypeAssertion(assertion) => {
        self.add_target_root_write(&assertion.expression, WriteKind::Reassignment)
      },
      _ => {
        // `super.x = 1` binds no module-level name (SWC's `SuperProp`).
        if let Some(member) = target.as_member_expression()
          && !matches!(member.object(), Expression::Super(_))
        {
          self.add_member_root_write(member);
        }
      },
    }
  }

  /// The bindings SWC's walk met in an assignment pattern: SWC held every name an assignment
  /// or a `for-in`/`for-of` head writes as a `BindingIdent`, so its `visit_binding_ident`
  /// recorded each as a local binding. oxc holds them as references.
  fn add_target_bindings(&mut self, target: &AssignmentTarget<'a>) {
    match target {
      AssignmentTarget::AssignmentTargetIdentifier(ident) => self.binding_ident(&**ident),
      AssignmentTarget::ArrayAssignmentTarget(array) => {
        for element in array.elements.iter().flatten() {
          self.add_maybe_default_bindings(element);
        }
        if let Some(rest) = &array.rest {
          self.add_target_bindings(&rest.target);
        }
      },
      AssignmentTarget::ObjectAssignmentTarget(object) => {
        for property in &object.properties {
          match property {
            AssignmentTargetProperty::AssignmentTargetPropertyIdentifier(assign) => {
              self.binding_ident(&assign.binding)
            },
            AssignmentTargetProperty::AssignmentTargetPropertyProperty(key_value) => {
              self.add_maybe_default_bindings(&key_value.binding)
            },
          }
        }
        if let Some(rest) = &object.rest {
          self.add_target_bindings(&rest.target);
        }
      },
      _ => {},
    }
  }

  fn add_maybe_default_bindings(&mut self, target: &AssignmentTargetMaybeDefault<'a>) {
    match target {
      AssignmentTargetMaybeDefault::AssignmentTargetWithDefault(with_default) => {
        self.add_target_bindings(&with_default.binding)
      },
      _ => self.add_target_bindings(target.to_assignment_target()),
    }
  }

  fn record_known_call(&mut self, call: &CallExpression<'a>) {
    let callee = stylex_ast::ast::convertors::normalize_expr(&call.callee);
    let arguments = &call.arguments;
    if let Some(known) = known_callee(callee) {
      self.known_calls.push(KnownCall {
        callee: known,
        arguments: arguments
          .iter()
          .map(|arg| arg.as_expression().and_then(expression_root_id))
          .collect(),
        array_receiver: None,
      });
      return;
    }
    let Some(member) = member_target(callee) else {
      return;
    };
    let Some(method) = member_property_name(member) else {
      return;
    };
    let callback = if matches!(
      method,
      "map"
        | "forEach"
        | "filter"
        | "some"
        | "every"
        | "find"
        | "findIndex"
        | "flatMap"
        | "reduce"
        | "reduceRight"
    ) {
      arguments
        .first()
        .and_then(|arg| arg.as_expression())
        .and_then(known_callee)
    } else {
      None
    };
    if let (Some(callback), Some(receiver)) = (callback, expression_root_id(member.object())) {
      let mapped = if matches!(method, "reduce" | "reduceRight") {
        vec![
          arguments
            .get(1)
            .and_then(|arg| arg.as_expression())
            .and_then(expression_root_id),
          Some(receiver),
          None,
          Some(receiver),
        ]
      } else {
        vec![Some(receiver), None, Some(receiver)]
      };
      self.known_calls.push(KnownCall {
        callee: callback,
        arguments: mapped,
        array_receiver: Some(receiver),
      });
    }
  }

  /// Record mutations by a method call, plain (`arr.push(1)`) or optional (`arr?.push(1)`).
  fn add_call_mutation_writes(&mut self, call: &CallExpression<'a>) {
    let Some(member_expression) = member_target(&call.callee) else {
      return;
    };

    let Some(property) = member_property_name(member_expression) else {
      // A computed method name is unknown; recording it would deopt every computed call.
      return;
    };

    // Mutating array methods invalidate the receiver chain's root binding.
    if MUTATING_ARRAY_METHODS.contains(property) {
      self.add_member_root_write(member_expression);
    }

    // `Object.assign(target, …)` and friends mutate their first argument. Matching the `Object`
    // name over-approximates: a shadowed `Object` only costs a deopt.
    if MUTATING_OBJECT_METHODS.contains(property)
      && matches!(member_expression.object(), Expression::Identifier(object) if object.name == "Object")
      && let Some(first_argument) = call.arguments.first().and_then(|arg| arg.as_expression())
    {
      self.add_target_root_write(first_argument, WriteKind::Mutation);
    }
  }

  /// SWC's `visit_fn_decl`.
  fn function_declaration(&mut self, function: &Function<'a>, flags: ScopeFlags) {
    if let Some(ident) = &function.id {
      self.functions.insert(
        ident.to_id(),
        function.params.items.iter().map(parameter_id).collect(),
      );
      // Function declarations in modules are block-scoped.
      self.add_local_binding(ident, false);
    }
    // SWC's `visit_function`.
    self.record_parameter_faults(&function.params);
    self.in_scope(function.span, ScopeKind::Function, |this| {
      walk::walk_function(this, function, flags);
    });
  }

  /// SWC's `visit_fn_expr` (and `visit_function` for methods, which have no name).
  fn function_expression(&mut self, function: &Function<'a>, flags: ScopeFlags) {
    self.record_parameter_faults(&function.params);
    self.in_scope(function.span, ScopeKind::Function, |this| {
      if let Some(ident) = &function.id {
        // A named function expression's name is bound only inside its body.
        this.add_local_binding(ident, false);
      }
      walk::walk_function(this, function, flags);
    });
  }

  /// SWC's `visit_class_expr`.
  fn class_expression(&mut self, class: &Class<'a>) {
    self.in_scope(class.span, ScopeKind::Block, |this| {
      if let Some(ident) = &class.id {
        // A named class expression's name is visible inside the class body.
        this.add_local_binding(ident, false);
      }
      walk::walk_class(this, class);
    });
  }
}

fn expression_root_id<'a>(expression: &Expression<'a>) -> Option<Id<'a>> {
  let expression = stylex_ast::ast::convertors::normalize_expr(expression);
  if let Expression::Identifier(ident) = expression {
    return Some(ident.to_id());
  }
  if let Some(member) = member_target(expression) {
    return expression_root_id(member.object());
  }
  match expression {
    Expression::TSNonNullExpression(value) => expression_root_id(&value.expression),
    Expression::TSInstantiationExpression(value) => expression_root_id(&value.expression),
    _ => None,
  }
}

/// SWC's `Pat::Ident` parameter, or the name a defaulted one binds.
fn parameter_id<'a>(parameter: &FormalParameter<'a>) -> Option<Id<'a>> {
  pattern_id(&parameter.pattern)
}

fn pattern_id<'a>(pattern: &BindingPattern<'a>) -> Option<Id<'a>> {
  match pattern {
    BindingPattern::BindingIdentifier(binding) => Some(binding.to_id()),
    BindingPattern::AssignmentPattern(assign) => pattern_id(&assign.left),
    _ => None,
  }
}

fn known_callee<'a>(expression: &Expression<'a>) -> Option<KnownCallee<'a>> {
  match stylex_ast::ast::convertors::normalize_expr(expression) {
    Expression::Identifier(ident) => Some(KnownCallee::Binding(ident.to_id())),
    Expression::ArrowFunctionExpression(arrow) => Some(KnownCallee::Parameters(
      arrow.params.items.iter().map(parameter_id).collect(),
    )),
    Expression::FunctionExpression(function) => Some(KnownCallee::Parameters(
      function.params.items.iter().map(parameter_id).collect(),
    )),
    _ => None,
  }
}

/// SWC's `MemberExpr`: a member expression whose object is not `super` (SWC's `SuperProp`).
fn plain_member<'b, 'a>(expression: &'b Expression<'a>) -> Option<&'b MemberExpression<'a>> {
  expression
    .as_member_expression()
    .filter(|member| !matches!(member.object(), Expression::Super(_)))
}

/// The member at the end of an optional chain (SWC's `OptChainBase::Member`).
fn chain_member<'b, 'a>(element: &'b ChainElement<'a>) -> Option<&'b MemberExpression<'a>> {
  element
    .as_member_expression()
    .filter(|member| !matches!(member.object(), Expression::Super(_)))
}

/// The member expression an expression resolves to through parens, TS wrappers and `obj?.x`.
fn member_target<'b, 'a>(expression: &'b Expression<'a>) -> Option<&'b MemberExpression<'a>> {
  match expression {
    Expression::StaticMemberExpression(_)
    | Expression::ComputedMemberExpression(_)
    | Expression::PrivateFieldExpression(_) => plain_member(expression),
    Expression::ParenthesizedExpression(paren) => member_target(&paren.expression),
    Expression::TSNonNullExpression(non_null) => member_target(&non_null.expression),
    Expression::TSAsExpression(ts_as) => member_target(&ts_as.expression),
    Expression::TSSatisfiesExpression(satisfies) => member_target(&satisfies.expression),
    Expression::TSTypeAssertion(assertion) => member_target(&assertion.expression),
    Expression::TSInstantiationExpression(instantiation) => {
      member_target(&instantiation.expression)
    },
    Expression::ChainExpression(chain) => chain_member(&chain.expression),
    _ => None,
  }
}

/// [`member_target`] for a simple assignment target (oxc holds `(o.x)` there without parens).
fn simple_target_member<'b, 'a>(
  target: &'b SimpleAssignmentTarget<'a>,
) -> Option<&'b MemberExpression<'a>> {
  match target {
    SimpleAssignmentTarget::TSNonNullExpression(non_null) => member_target(&non_null.expression),
    SimpleAssignmentTarget::TSAsExpression(ts_as) => member_target(&ts_as.expression),
    SimpleAssignmentTarget::TSSatisfiesExpression(satisfies) => {
      member_target(&satisfies.expression)
    },
    SimpleAssignmentTarget::TSTypeAssertion(assertion) => member_target(&assertion.expression),
    SimpleAssignmentTarget::AssignmentTargetIdentifier(_) => None,
    _ => target
      .as_member_expression()
      .filter(|member| !matches!(member.object(), Expression::Super(_))),
  }
}

/// The static name of a member property (`obj.push`, `obj["push"]`), or `None` if dynamic.
fn member_property_name<'b>(member: &'b MemberExpression<'_>) -> Option<&'b str> {
  match member_prop(member) {
    MemberProp::Ident(ident) => Some(ident.name.as_str()),
    MemberProp::Computed(computed) => match computed {
      // A lone-surrogate name can't match any method name; treat it as unknown.
      Expression::StringLiteral(string) => string.value.as_str(),
      _ => None,
    },
    MemberProp::PrivateName(_) => None,
  }
}

impl<'a> Visit<'a> for ModuleBindingsCollector<'a> {
  fn visit_labeled_statement(&mut self, node: &LabeledStatement<'a>) {
    // Function-local labels do not belong to the program's UID namespace.
    if self.nearest_function_scope() == MODULE_SCOPE_SPAN {
      self.bound_name(node.label.name.as_str());
    }
    self.visit_statement(&node.body);
  }
  fn visit_break_statement(&mut self, _: &BreakStatement<'a>) {}
  fn visit_continue_statement(&mut self, _: &ContinueStatement<'a>) {}

  fn visit_variable_declarator(&mut self, decl: &VariableDeclarator<'a>) {
    if !matches!(&decl.id, BindingPattern::BindingIdentifier(_)) {
      self.record_opaque_pattern(
        &decl.id,
        OpaqueDeclarationFault {
          kind: OpaqueDeclarationKind::VariableDeclarator,
          span: decl.span,
        },
      );
    }
    if let BindingPattern::BindingIdentifier(binding) = &decl.id
      && let Some(initializer) = decl
        .init
        .as_ref()
        .map(stylex_ast::ast::convertors::normalize_expr)
    {
      let id = binding.to_id();
      if let Some(source) = expression_root_id(initializer) {
        self.binding_aliases.entry(id).or_default().insert(source);
        self.binding_aliases.entry(source).or_default().insert(id);
        if matches!(initializer, Expression::Identifier(_)) {
          self.array_aliases.entry(id).or_default().insert(source);
          self.array_aliases.entry(source).or_default().insert(id);
        }
      }
      match initializer {
        Expression::ArrayExpression(_) => {
          self.array_bindings.insert(id);
        },
        Expression::ArrowFunctionExpression(arrow) => {
          self
            .functions
            .insert(id, arrow.params.items.iter().map(parameter_id).collect());
        },
        Expression::FunctionExpression(function) => {
          self
            .functions
            .insert(id, function.params.items.iter().map(parameter_id).collect());
        },
        _ => {},
      }
    }
    walk::walk_variable_declarator(self, decl);
  }

  fn visit_identifier_reference(&mut self, ident: &IdentifierReference<'a>) {
    self.bound_name(ident.name.as_str());
  }

  fn visit_import_declaration(&mut self, import_decl: &ImportDeclaration<'a>) {
    // Import locals are bindings in every mode; imports contain no write targets.
    for specifier in import_decl.specifiers.iter().flatten() {
      let local = local_binding_of(specifier);

      self.declared_bindings.insert(local.to_id());
      // Import locals never count as a re-binding that shadows another import.
      self.bound_name(local.name.as_str());
    }

    if !self.collect_sx_bindings {
      return;
    }

    self
      .import_sources
      .push(convert_atom_to_string(&import_decl.source.value));
  }

  fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
    match function.r#type {
      FunctionType::FunctionDeclaration | FunctionType::TSDeclareFunction => {
        self.function_declaration(function, flags)
      },
      FunctionType::FunctionExpression | FunctionType::TSEmptyBodyFunctionExpression => {
        self.function_expression(function, flags)
      },
    }
  }

  fn visit_arrow_function_expression(&mut self, arrow_expr: &ArrowFunctionExpression<'a>) {
    self.record_parameter_faults(&arrow_expr.params);
    self.in_scope(arrow_expr.span, ScopeKind::Function, |this| {
      walk::walk_arrow_function_expression(this, arrow_expr);
    });
  }

  fn visit_class(&mut self, class: &Class<'a>) {
    match class.r#type {
      ClassType::ClassExpression => self.class_expression(class),
      ClassType::ClassDeclaration => {
        if let Some(ident) = &class.id {
          // Class declarations are block-scoped, not hoisted.
          self.add_local_binding(ident, false);
        }
        walk::walk_class(self, class);
      },
    }
  }

  fn visit_export_default_declaration(&mut self, export: &ExportDefaultDeclaration<'a>) {
    // SWC held `export default function f() {}` and `export default class C {}` as
    // expressions (`DefaultDecl::Fn(FnExpr)`, `DefaultDecl::Class(ClassExpr)`).
    match &export.declaration {
      ExportDefaultDeclarationKind::FunctionDeclaration(function) => {
        self.function_expression(function, ScopeFlags::Function)
      },
      ExportDefaultDeclarationKind::ClassDeclaration(class) => self.class_expression(class),
      _ => walk::walk_export_default_declaration(self, export),
    }
  }

  fn visit_block_statement(&mut self, block_stmt: &BlockStatement<'a>) {
    self.in_scope(block_stmt.span, ScopeKind::Block, |this| {
      walk::walk_block_statement(this, block_stmt);
    });
  }

  /// SWC held a function's body as a block statement.
  fn visit_function_body(&mut self, body: &FunctionBody<'a>) {
    self.in_scope(body.span, ScopeKind::Block, |this| {
      walk::walk_function_body(this, body);
    });
  }

  /// SWC held a static block's body as a block statement.
  fn visit_static_block(&mut self, block: &StaticBlock<'a>) {
    self.in_scope(block.span, ScopeKind::Block, |this| {
      walk::walk_static_block(this, block);
    });
  }

  fn visit_catch_clause(&mut self, catch_clause: &CatchClause<'a>) {
    self.in_scope(catch_clause.span, ScopeKind::Block, |this| {
      walk::walk_catch_clause(this, catch_clause);
    });
  }

  fn visit_variable_declaration(&mut self, var_decl: &VariableDeclaration<'a>) {
    if var_decl.kind.is_using() {
      // SWC's `UsingDecl` is not a `VarDecl`.
      walk::walk_variable_declaration(self, var_decl);
      return;
    }
    let previous = self.current_var_kind.replace(var_decl.kind);
    walk::walk_variable_declaration(self, var_decl);
    self.current_var_kind = previous;
  }

  fn visit_binding_identifier(&mut self, binding_ident: &BindingIdentifier<'a>) {
    self.binding_ident(binding_ident);
  }

  fn visit_assignment_expression(&mut self, assign_expression: &AssignmentExpression<'a>) {
    match &assign_expression.left {
      AssignmentTarget::ArrayAssignmentTarget(array_pattern) => {
        self.add_array_pattern_writes(array_pattern)
      },
      AssignmentTarget::ObjectAssignmentTarget(object_pattern) => {
        self.add_object_pattern_writes(object_pattern)
      },
      target => self.add_simple_target_write(target.to_simple_assignment_target()),
    }
    self.add_target_bindings(&assign_expression.left);

    walk::walk_assignment_expression(self, assign_expression);
  }

  fn visit_update_expression(&mut self, update_expression: &UpdateExpression<'a>) {
    match &update_expression.argument {
      SimpleAssignmentTarget::AssignmentTargetIdentifier(ident) => {
        self.add_binding_write(ident, WriteKind::Reassignment)
      },
      SimpleAssignmentTarget::TSAsExpression(ts_as) => {
        self.add_target_root_write(&ts_as.expression, WriteKind::Reassignment)
      },
      SimpleAssignmentTarget::TSSatisfiesExpression(satisfies) => {
        self.add_target_root_write(&satisfies.expression, WriteKind::Reassignment)
      },
      SimpleAssignmentTarget::TSNonNullExpression(non_null) => {
        self.add_target_root_write(&non_null.expression, WriteKind::Reassignment)
      },
      SimpleAssignmentTarget::TSTypeAssertion(assertion) => {
        self.add_target_root_write(&assertion.expression, WriteKind::Reassignment)
      },
      target => {
        if let Some(member) = target.as_member_expression()
          && !matches!(member.object(), Expression::Super(_))
        {
          // SWC's `add_target_root_write` on a member crosses one hop from `Reassignment`.
          self.add_target_root_write(member.object(), WriteKind::Mutation);
        }
      },
    }

    walk::walk_update_expression(self, update_expression);
  }

  fn visit_unary_expression(&mut self, unary_expression: &UnaryExpression<'a>) {
    // `delete obj.x` mutates `obj`; `delete someBinding` changes nothing.
    if unary_expression.operator == UnaryOperator::Delete
      && let Some(member_expression) = member_target(&unary_expression.argument)
    {
      self.add_member_root_write(member_expression);
    }

    walk::walk_unary_expression(self, unary_expression);
  }

  /// SWC's `visit_call_expr` and `visit_opt_chain_expr` (an optional call): oxc keeps a call
  /// in a chain as a call.
  fn visit_call_expression(&mut self, call_expression: &CallExpression<'a>) {
    self.record_known_call(call_expression);
    self.add_call_mutation_writes(call_expression);

    walk::walk_call_expression(self, call_expression);
  }

  fn visit_for_in_statement(&mut self, for_in_statement: &ForInStatement<'a>) {
    if let Some(target) = for_in_statement.left.as_assignment_target() {
      self.add_pattern_writes(target);
      self.add_target_bindings(target);
    }

    walk::walk_for_in_statement(self, for_in_statement);
  }

  fn visit_for_of_statement(&mut self, for_of_statement: &ForOfStatement<'a>) {
    if let Some(receiver) = expression_root_id(&for_of_statement.right) {
      let ids = match &for_of_statement.left {
        ForStatementLeft::VariableDeclaration(vars) => vars
          .declarations
          .iter()
          .filter_map(|decl| pattern_id(&decl.id))
          .collect(),
        target => match target.as_assignment_target() {
          Some(AssignmentTarget::AssignmentTargetIdentifier(ident)) => vec![ident.to_id()],
          _ => Vec::new(),
        },
      };
      self.iterations.push((ids, receiver));
    }
    if let Some(target) = for_of_statement.left.as_assignment_target() {
      self.add_pattern_writes(target);
      self.add_target_bindings(target);
    }

    walk::walk_for_of_statement(self, for_of_statement);
  }

  // Names SWC held as a plain `Ident` (its `visit_ident`), which oxc holds as binding
  // identifiers or identifier names.

  fn visit_ts_type_parameter(&mut self, parameter: &TSTypeParameter<'a>) {
    self.ident_name(&parameter.name.name);
    if let Some(constraint) = &parameter.constraint {
      self.visit_ts_type(constraint);
    }
    if let Some(default) = &parameter.default {
      self.visit_ts_type(default);
    }
  }

  fn visit_ts_interface_declaration(&mut self, interface: &TSInterfaceDeclaration<'a>) {
    self.ident_name(&interface.id.name);
    if let Some(parameters) = &interface.type_parameters {
      self.visit_ts_type_parameter_declaration(parameters);
    }
    for heritage in &interface.extends {
      self.visit_ts_interface_heritage(heritage);
    }
    self.visit_ts_interface_body(&interface.body);
  }

  fn visit_ts_type_alias_declaration(&mut self, alias: &TSTypeAliasDeclaration<'a>) {
    self.ident_name(&alias.id.name);
    if let Some(parameters) = &alias.type_parameters {
      self.visit_ts_type_parameter_declaration(parameters);
    }
    self.visit_ts_type(&alias.type_annotation);
  }

  fn visit_ts_enum_declaration(&mut self, enumeration: &TSEnumDeclaration<'a>) {
    self.ident_name(&enumeration.id.name);
    self.visit_ts_enum_body(&enumeration.body);
  }

  fn visit_ts_enum_member(&mut self, member: &TSEnumMember<'a>) {
    if let TSEnumMemberName::Identifier(name) = &member.id {
      self.ident_name(&name.name);
    }
    if let Some(initializer) = &member.initializer {
      self.visit_expression(initializer);
    }
  }

  fn visit_ts_namespace_declaration(&mut self, module: &TSNamespaceDeclaration<'a>) {
    self.ident_name(&module.id.name);
    self.visit_ts_namespace_declaration_body(&module.body);
  }

  fn visit_ts_import_equals_declaration(&mut self, import: &TSImportEqualsDeclaration<'a>) {
    self.ident_name(&import.id.name);
    self.visit_ts_module_reference(&import.module_reference);
  }

  fn visit_ts_type_predicate(&mut self, predicate: &TSTypePredicate<'a>) {
    if let TSTypePredicateName::Identifier(name) = &predicate.parameter_name {
      self.ident_name(&name.name);
    }
    if let Some(annotation) = &predicate.type_annotation {
      self.visit_ts_type_annotation(annotation);
    }
  }

  fn visit_ts_import_type_qualifier(&mut self, qualifier: &TSImportTypeQualifier<'a>) {
    match qualifier {
      TSImportTypeQualifier::Identifier(name) => self.ident_name(&name.name),
      TSImportTypeQualifier::QualifiedName(name) => self.visit_ts_import_type_qualifier(&name.left),
    }
  }

  /// SWC held a type member's key as an expression, so a plain name was an `Ident`.
  fn visit_ts_property_signature(&mut self, signature: &TSPropertySignature<'a>) {
    if !signature.computed
      && let PropertyKey::StaticIdentifier(name) = &signature.key
    {
      self.ident_name(&name.name);
    }
    walk::walk_ts_property_signature(self, signature);
  }

  fn visit_ts_method_signature(&mut self, signature: &TSMethodSignature<'a>) {
    if !signature.computed
      && let PropertyKey::StaticIdentifier(name) = &signature.key
    {
      self.ident_name(&name.name);
    }
    walk::walk_ts_method_signature(self, signature);
  }

  /// SWC held an index signature's parameter as a binding (`TsFnParam::Ident`).
  fn visit_ts_index_signature_name(&mut self, name: &TSIndexSignatureName<'a>) {
    let id: Id<'a> = (name.name, stylex_oxc_ast::Ctxt::EMPTY);
    self.binding_ident(&id);
    self.visit_ts_type_annotation(&name.type_annotation);
  }

  fn visit_export_specifier(&mut self, specifier: &ExportSpecifier<'a>) {
    for name in [&specifier.local, &specifier.exported] {
      match name {
        ModuleExportName::IdentifierName(name) => self.ident_name(&name.name),
        ModuleExportName::IdentifierReference(name) => self.ident_name(&name.name),
        ModuleExportName::StringLiteral(_) => {},
      }
    }
  }

  fn visit_export_all_declaration(&mut self, export: &ExportAllDeclaration<'a>) {
    if let Some(ModuleExportName::IdentifierName(name)) = &export.exported {
      self.ident_name(&name.name);
    }
  }

  /// SWC held JSX element names as identifiers (`<div>` too), and `this` as one named `this`.
  fn visit_jsx_element_name(&mut self, name: &JSXElementName<'a>) {
    match name {
      JSXElementName::Identifier(name) => self.ident_name(&name.name),
      JSXElementName::IdentifierReference(name) => self.ident_name(&name.name),
      JSXElementName::ThisExpression(_) => self.ident_name("this"),
      JSXElementName::MemberExpression(member) => {
        let mut object = &member.object;
        loop {
          match object {
            JSXMemberExpressionObject::IdentifierReference(name) => {
              self.ident_name(&name.name);
              break;
            },
            JSXMemberExpressionObject::ThisExpression(_) => {
              self.ident_name("this");
              break;
            },
            JSXMemberExpressionObject::MemberExpression(inner) => object = &inner.object,
          }
        }
      },
      JSXElementName::NamespacedName(_) => {},
    }
  }
}

/// The bindings the program's top level declares.
fn module_root_bindings<'a>(module: &Program<'a>) -> FxHashSet<Id<'a>> {
  #[derive(Default)]
  struct PatternBindings<'a>(FxHashSet<Id<'a>>);
  impl<'a> Visit<'a> for PatternBindings<'a> {
    fn visit_binding_identifier(&mut self, binding: &BindingIdentifier<'a>) {
      self.0.insert(binding.to_id());
    }
    fn visit_expression(&mut self, _: &Expression<'a>) {}
    fn visit_function(&mut self, _: &Function<'a>, _: ScopeFlags) {}
    fn visit_ts_type(&mut self, _: &stylex_oxc_ast::ast::TSType<'a>) {}
    fn visit_ts_type_annotation(&mut self, _: &stylex_oxc_ast::ast::TSTypeAnnotation<'a>) {}
    // SWC held an `AssignPat`'s default as an expression, so the walk skipped it.
    fn visit_assignment_pattern(&mut self, pattern: &stylex_oxc_ast::ast::AssignmentPattern<'a>) {
      self.visit_binding_pattern(&pattern.left);
    }
  }
  fn declaration<'a>(decl: &Declaration<'a>, ids: &mut FxHashSet<Id<'a>>) {
    match decl {
      Declaration::VariableDeclaration(vars) => {
        for variable in &vars.declarations {
          let mut pattern = PatternBindings::default();
          pattern.visit_binding_pattern(&variable.id);
          ids.extend(pattern.0);
        }
      },
      Declaration::FunctionDeclaration(function) => {
        if let Some(ident) = &function.id {
          ids.insert(ident.to_id());
        }
      },
      Declaration::ClassDeclaration(class) => {
        if let Some(ident) = &class.id {
          ids.insert(ident.to_id());
        }
      },
      Declaration::TSTypeAliasDeclaration(alias) => {
        ids.insert(alias.id.to_id());
      },
      Declaration::TSInterfaceDeclaration(interface) => {
        ids.insert(interface.id.to_id());
      },
      Declaration::TSEnumDeclaration(enumeration) => {
        ids.insert(enumeration.id.to_id());
      },
      Declaration::TSNamespaceDeclaration(namespace) => {
        ids.insert(namespace.id.to_id());
      },
      Declaration::TSExternalModuleDeclaration(_) | Declaration::TSGlobalDeclaration(_) => {},
      Declaration::TSImportEqualsDeclaration(import) => {
        ids.insert(import.id.to_id());
      },
    }
  }
  let mut ids = FxHashSet::default();
  for item in &module.body {
    match item {
      Statement::ExportDeclaration(export) => declaration(&export.declaration, &mut ids),
      Statement::ImportDeclaration(import) => {
        for specifier in import.specifiers.iter().flatten() {
          ids.insert(local_binding_of(specifier).to_id());
        }
      },
      Statement::ExportDefaultDeclaration(export) => match &export.declaration {
        ExportDefaultDeclarationKind::ClassDeclaration(class) => {
          if let Some(ident) = &class.id {
            ids.insert(ident.to_id());
          }
        },
        ExportDefaultDeclarationKind::FunctionDeclaration(function) => {
          if let Some(ident) = &function.id {
            ids.insert(ident.to_id());
          }
        },
        ExportDefaultDeclarationKind::TSInterfaceDeclaration(interface) => {
          ids.insert(interface.id.to_id());
        },
        _ => {},
      },
      statement => {
        if let Some(decl) = statement.as_declaration() {
          declaration(decl, &mut ids);
        }
      },
    }
  }
  ids
}

impl<'a> StyleXTransform<'a> {
  /// SWC's `visit_mut_program`: a `Script` was promoted to a `Module` for the pipeline and
  /// restored when no module declaration was added. oxc keeps both in one `Program`, so only
  /// the source type changes: to a module when a module declaration was added.
  pub(crate) fn visit_mut_program_impl(&mut self, program: &mut Program<'a>) {
    let was_script = program.source_type.is_script();

    self.visit_mut_module_impl(program);

    if was_script && program.body.iter().any(|item| item.is_module_declaration()) {
      program.source_type = program.source_type.with_module(true);
    }
  }

  pub(crate) fn visit_mut_module_impl(&mut self, module: &mut Program<'a>) {
    self
      .state
      .adopt_module_root_bindings(module_root_bindings(module));
    // Recorded unconditionally: `memoize_module` can re-parse on demand, so key-span lookups
    // need the base even on configurations that skip the memo.
    self.state.set_input_module_base(ModuleBase::of(module));

    // Arena clone; the state decides whether release builds need it (file unreadable from disk).
    self
      .state
      .keep_module_source_copy(module, cfg!(debug_assertions));

    self.discover_module(module);

    if !self.state.has_import_paths() && self.state.atom_imports.is_empty() {
      self.sites = None;
      return;
    }

    // Discovery collects lexical binding writes before CommonJS loaders or sx bindings are
    // classified.

    self.transform_producers(module);
    self.add_logged_sites();
    self.transform_atoms(module);
    self.transform_consumers(module);
    self.sites = None;
    self.finalize_module(module);
  }

  /// Discovery pass: one `Discover` walk that populates import state, rewrites compiled-JSX `sx`
  /// attributes, counts references and pre-fills top-level declarations.
  pub(crate) fn discover_module(&mut self, module: &mut Program<'a>) {
    self.state.cycle = TransformationCycle::Discover;

    // Require-loader identity is read during discovery even when sx is disabled.
    let mut collector = if self.state.options.sx_prop_name.is_some() {
      ModuleBindingsCollector::for_sx()
    } else {
      ModuleBindingsCollector::writes_only()
    };
    // About one binding per 64 bytes of source (both sets are only asked about).
    let expected = module.source_text.len() / 64;
    collector.bound_names.reserve(expected);
    collector.declared_bindings.reserve(expected);
    collector.visit_program(module);
    self
      .state
      .adopt_opaque_declaration_faults(std::mem::take(&mut collector.opaque_declaration_faults));
    self
      .state
      .adopt_binding_writes(collector.take_binding_writes());
    self.state.bound_names = collector.bound_names;
    if self.state.options.sx_prop_name.is_some() {
      self.state.existing_import_sources = collector.import_sources;
      self.state.local_rebinding_scopes = collector.local_rebinding_scopes;
    }

    // Only StyleX calls are looked up, and the StyleX bindings are known once the walk is done.
    self.state.defer_call_keys();
    self.visit_mut_module_items_impl(&mut module.body);

    if self.state.has_import_paths() {
      // The walk changes the program only where it logs a change.
      let log = &self.emit_log;
      self.state.set_discovery_changes(Some(
        log
          .replaced_exprs
          .iter()
          .map(|(span, _)| *span)
          .chain(log.modified_exprs.iter().copied())
          .chain(log.modified_jsx_openings.iter().copied())
          .chain(log.touched.iter().copied())
          .chain(log.unlogged.iter().copied())
          .chain(log.removed_statements.iter().copied()),
      ));
      fill_top_level_expressions(module, &mut self.state);
      self
        .state
        .set_discovery_changes(None::<std::iter::Empty<stylex_oxc_ast::span::Span>>);
      // Positions are asked only of StyleX calls, which the sites cover.
      self.sites = self.find_sites();
      let sites = self.sites.as_ref();
      fill_call_positions_skipping(
        module,
        &mut self.state,
        |statement| {
          sites.is_some_and(|sites| {
            sites.skips_statement(statement, stylex_oxc_ast::span::GetSpan::span(statement))
          })
        },
        |expr| sites.is_some_and(|sites| sites.skips_expression(expr)),
      );
    }
    let roots: Vec<String> = self
      .state
      .stylex_binding_names()
      .map(str::to_owned)
      .collect();
    self
      .state
      .settle_call_keys(&roots.iter().map(String::as_str).collect());
  }

  /// Producer pass: transforms `stylex.create`, `defineVars`, `keyframes`, etc.
  pub(crate) fn transform_producers(&mut self, module: &mut Program<'a>) {
    self.state.cycle = TransformationCycle::TransformProducers;
    self.visit_mut_module_items_impl(&mut module.body);
  }

  /// Consumer pass (`stylex.props` / `stylex.attrs`), then merges pending insertions into the
  /// body. Runtime helpers need `runtime_injection`; hoisted dynamic-style consts always emit.
  pub(crate) fn transform_consumers(&mut self, module: &mut Program<'a>) {
    self.state.cycle = TransformationCycle::TransformConsumers;
    self.visit_mut_module_items_impl(&mut module.body);

    let runtime_injection = self.state.options.runtime_injection.is_some();
    // An authored import that gains specifiers changes in place.
    for span in stylex_state::state_manager::augmented_import_spans(&self.state) {
      self.emit_log.touch(span);
    }
    flush_pending_insertions(&mut self.state, &mut module.body, runtime_injection);
  }

  /// Cleanup: materialize deferred JSX spreads, build the decl-reference graph, compute the live
  /// set, then sweep unused declarations in one forward pass.
  pub(crate) fn finalize_module(&mut self, module: &mut Program<'a>) {
    // Runs first so the graph sees the final JSX shape.
    let rewritten_openings = mark_style_vars_to_keep(module, &mut self.state);
    self
      .emit_log
      .modified_jsx_openings
      .extend(rewritten_openings);

    // Captured after inlining, so it holds only references that survive into the output.
    build_decl_use_graph(module, &mut self.state);

    // Compute the live set up front for one membership check per declarator.
    self.state.live_set = compute_live_set(&self.state);

    self.state.cycle = TransformationCycle::Finalize;

    self.visit_mut_module_items_impl(&mut module.body);
  }
}

#[cfg(test)]
#[path = "tests/known_writes.rs"]
mod known_writes;

#[cfg(test)]
#[path = "tests/module_bindings_collector_tests.rs"]
mod tests;
