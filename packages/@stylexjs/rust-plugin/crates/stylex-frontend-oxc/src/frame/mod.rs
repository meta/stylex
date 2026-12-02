//! Code frames on oxc: what `stylex-diagnostics/src/code_frame.rs` does to
//! show where StyleX refused a style, without SWC.
//!
//! - [`FrameModule`] parses the module the frame quotes and normalizes it as
//!   today: TypeScript removed ([`strip_types`], the port of
//!   `strip_types.rs`), then `"a".concat(b)` calls and simple templates
//!   rewritten ([`convert_templates`], `TplConverter`).
//! - [`FrameModule::find_expression`] finds the fault expression by
//!   structure (`find_expression_span`): the first expression, in SWC's
//!   visit order (types skipped), equal to it ignoring spans (binding annotations of the target
//!   dropped first, as `Cleaner` does), else the first equal to its
//!   template-converted form.
//! - [`LineIndex`](crate::line_index::LineIndex) gives the line SWC's source
//!   map gives (`try_get_span_line_number`), and [`render`] prints the frame
//!   as SWC's emitter does.
//!
//! Known differences from the IR path: oxc's `ContentEq` ignores `raw`, so
//! `'a'` and `"a"` are the same expression here (SWC's `eq_ignore_span`
//! tells them apart); parameter properties' and fields' assignments go
//! after the first top-level `super(...)` statement of the constructor (SWC's
//! `inject_after_super` also looks inside nested statements). Both only
//! change which of two equal expressions is found first.

pub mod render;

use oxc_allocator::{Allocator, CloneIn, TakeIn};
use oxc_ast::ast::*;
use oxc_ast::builder::AstBuilder;
use oxc_ast_visit::{Visit, VisitMut, walk, walk_mut};
use oxc_span::{ContentEq, GetSpan, SPAN, Span};
use oxc_syntax::scope::ScopeFlags;

pub use render::{FrameSource, Level, render, stylex_error};

use crate::line_index::LineIndex;
use crate::{Dialect, SourceType};

/// A module parsed and normalized for finding fault expressions.
pub struct FrameModule<'a> {
  pub program: Program<'a>,
  pub index: LineIndex,
}

impl<'a> FrameModule<'a> {
  /// Parses `source` (as `dialect`) and normalizes it. The error is the
  /// parser's first message.
  pub fn parse(
    allocator: &'a Allocator,
    source: &'a str,
    dialect: Dialect,
    source_type: SourceType,
  ) -> Result<Self, String> {
    let ret = oxc_parser::Parser::new(
      allocator,
      source,
      crate::oxc_source_type(dialect, source_type),
    )
    .with_options(oxc_parser::ParseOptions {
      preserve_parens: true,
      ..oxc_parser::ParseOptions::default()
    })
    .parse();
    if let Some(error) = ret.diagnostics.first() {
      return Err(error.message.to_string());
    }
    let mut program = ret.program;
    strip_types(allocator, &mut program);
    convert_templates(allocator, &mut program);
    // oxc's optimizer hints are not part of the IR's equality.
    crate::emit::ClearHints.visit_program(&mut program);
    Ok(Self {
      program,
      index: LineIndex::new(source),
    })
  }

  /// The span of the first expression equal to `target` (see the module
  /// docs), or `None`.
  ///
  /// Scope contexts count as in the IR search, which compares them: a
  /// target holding a function, arrow or block whose scope cell is set (a
  /// bound tree) never matches the unbound module.
  pub fn find_expression(&self, allocator: &'a Allocator, target: &Expression<'_>) -> Option<Span> {
    if has_scope_cells(target) {
      return None;
    }
    let mut cleaned = target.clone_in(allocator);
    Cleaner.visit_expression(&mut cleaned);
    crate::emit::ClearHints.visit_expression(&mut cleaned);
    if let Some(span) = find(&self.program, &cleaned) {
      return Some(span);
    }
    let mut converted = cleaned;
    let mut converter = TemplateConverter {
      ast: AstBuilder::new(allocator),
      alloc: allocator,
    };
    converter.visit_expression(&mut converted);
    find(&self.program, &converted)
  }

  /// The span of `name`'s declaration (`find_declaration_span`): a
  /// module-level declaration or import of it first, else the first
  /// declaration anywhere (declarator, function, class, binding). `None`
  /// when nothing declares it.
  pub fn find_declaration(&self, name: &str) -> Option<Span> {
    module_level_declaration(&self.program, name).or_else(|| {
      let mut finder = DeclarationFinder { name, found: None };
      finder.visit_program(&self.program);
      finder.found
    })
  }

  /// The 1-based line of `span`'s start.
  pub fn line(&self, span: Span) -> usize {
    self.index.line(span.start)
  }
}

fn binds_name(pattern: &BindingPattern<'_>, name: &str) -> bool {
  match pattern {
    BindingPattern::BindingIdentifier(id) => id.name == name,
    BindingPattern::ArrayPattern(array) => {
      array.elements.iter().flatten().any(|e| binds_name(e, name))
        || array
          .rest
          .as_ref()
          .is_some_and(|r| binds_name(&r.argument, name))
    },
    BindingPattern::ObjectPattern(object) => {
      object.properties.iter().any(|p| binds_name(&p.value, name))
        || object
          .rest
          .as_ref()
          .is_some_and(|r| binds_name(&r.argument, name))
    },
    BindingPattern::AssignmentPattern(a) => binds_name(&a.left, name),
  }
}

fn declared_by(declaration: &Declaration<'_>, name: &str) -> Option<Span> {
  match declaration {
    Declaration::VariableDeclaration(v) => v
      .declarations
      .iter()
      .find(|d| binds_name(&d.id, name))
      .map(|d| d.span),
    Declaration::FunctionDeclaration(f) => f
      .id
      .as_ref()
      .is_some_and(|id| id.name == name)
      .then_some(f.span),
    Declaration::ClassDeclaration(c) => c
      .id
      .as_ref()
      .is_some_and(|id| id.name == name)
      .then_some(c.span),
    Declaration::TSEnumDeclaration(e) => (!e.declare && e.id.name == name).then_some(e.span),
    // `namespace N` (not `module N`, not `declare`).
    Declaration::TSNamespaceDeclaration(m) => {
      (!m.declare && m.kind == TSNamespaceDeclarationKind::Namespace && m.id.name == name)
        .then_some(m.span)
    },
    _ => None,
  }
}

fn module_level_declaration(program: &Program<'_>, name: &str) -> Option<Span> {
  program.body.iter().find_map(|stmt| match stmt {
    Statement::ExportDeclaration(e) => declared_by(&e.declaration, name),
    Statement::ImportDeclaration(i) => i.specifiers.as_ref()?.iter().find_map(|s| {
      let (local, span) = match s {
        ImportDeclarationSpecifier::ImportSpecifier(x) => (&x.local, x.span),
        ImportDeclarationSpecifier::ImportDefaultSpecifier(x) => (&x.local, x.span),
        ImportDeclarationSpecifier::ImportNamespaceSpecifier(x) => (&x.local, x.span),
      };
      (local.name == name).then_some(span)
    }),
    Statement::ExportDefaultDeclaration(e) => match &e.declaration {
      ExportDefaultDeclarationKind::FunctionDeclaration(f) => f
        .id
        .as_ref()
        .is_some_and(|id| id.name == name)
        .then_some(f.span),
      ExportDefaultDeclarationKind::ClassDeclaration(c) => c
        .id
        .as_ref()
        .is_some_and(|id| id.name == name)
        .then_some(c.span),
      _ => None,
    },
    stmt => stmt.as_declaration().and_then(|d| declared_by(d, name)),
  })
}

/// `DeclarationFinder`: the first declaration of the name anywhere. Types
/// are not visited, and names SWC does not keep as binding identifiers
/// (imports, TypeScript declarations, type parameters) are skipped.
struct DeclarationFinder<'n> {
  name: &'n str,
  found: Option<Span>,
}

impl<'a> Visit<'a> for DeclarationFinder<'_> {
  fn visit_variable_declarator(&mut self, it: &VariableDeclarator<'a>) {
    if self.found.is_some() {
      return;
    }
    if binds_name(&it.id, self.name) {
      self.found = Some(it.span);
      return;
    }
    walk::walk_variable_declarator(self, it);
  }

  fn visit_function(&mut self, it: &Function<'a>, flags: ScopeFlags) {
    if self.found.is_some() {
      return;
    }
    if let Some(id) = &it.id
      && id.name == self.name
    {
      self.found = Some(it.span);
      return;
    }
    // The name was checked; visit the rest without it.
    for param in &it.params.items {
      self.visit_formal_parameter(param);
    }
    if let Some(rest) = &it.params.rest {
      self.visit_formal_parameter_rest(rest);
    }
    if let Some(body) = &it.body {
      self.visit_function_body(body);
    }
    let _ = flags;
  }

  fn visit_class(&mut self, it: &Class<'a>) {
    if self.found.is_some() {
      return;
    }
    if let Some(id) = &it.id
      && id.name == self.name
    {
      self.found = Some(it.span);
      return;
    }
    // SWC's order: decorators, body, then the superclass.
    for decorator in &it.decorators {
      self.visit_decorator(decorator);
    }
    self.visit_class_body(&it.body);
    if let Some(heritage) = &it.heritage {
      self.visit_expression(&heritage.expression);
    }
  }

  fn visit_method_definition(&mut self, it: &MethodDefinition<'a>) {
    self.visit_property_key(&it.key);
    self.visit_formal_parameters(&it.value.params);
    for decorator in &it.decorators {
      self.visit_decorator(decorator);
    }
    if let Some(body) = &it.value.body {
      self.visit_function_body(body);
    }
  }

  fn visit_property_definition(&mut self, it: &PropertyDefinition<'a>) {
    self.visit_property_key(&it.key);
    if let Some(value) = &it.value {
      self.visit_expression(value);
    }
    for decorator in &it.decorators {
      self.visit_decorator(decorator);
    }
  }

  fn visit_accessor_property(&mut self, it: &AccessorProperty<'a>) {
    self.visit_property_key(&it.key);
    if let Some(value) = &it.value {
      self.visit_expression(value);
    }
    for decorator in &it.decorators {
      self.visit_decorator(decorator);
    }
  }

  fn visit_binding_identifier(&mut self, it: &BindingIdentifier<'a>) {
    if self.found.is_none() && it.name == self.name {
      self.found = Some(it.span);
    }
  }

  fn visit_import_declaration(&mut self, _: &ImportDeclaration<'a>) {}

  fn visit_ts_enum_declaration(&mut self, it: &TSEnumDeclaration<'a>) {
    for member in &it.body.members {
      if let Some(init) = &member.initializer {
        self.visit_expression(init);
      }
    }
  }

  fn visit_ts_namespace_declaration(&mut self, it: &TSNamespaceDeclaration<'a>) {
    self.visit_ts_namespace_declaration_body(&it.body);
  }

  fn visit_ts_interface_declaration(&mut self, _: &TSInterfaceDeclaration<'a>) {}

  fn visit_ts_type_alias_declaration(&mut self, _: &TSTypeAliasDeclaration<'a>) {}

  fn visit_ts_type(&mut self, _: &TSType<'a>) {}

  fn visit_ts_type_annotation(&mut self, _: &TSTypeAnnotation<'a>) {}

  fn visit_ts_type_parameter_declaration(&mut self, _: &TSTypeParameterDeclaration<'a>) {}

  fn visit_ts_type_parameter_instantiation(&mut self, _: &TSTypeParameterInstantiation<'a>) {}
}

/// Whether a function, arrow or block in `e` carries a scope cell.
fn has_scope_cells(e: &Expression<'_>) -> bool {
  #[derive(Default)]
  struct Cells(bool);
  impl<'a> Visit<'a> for Cells {
    fn visit_function(&mut self, it: &Function<'a>, flags: ScopeFlags) {
      self.0 |= it.scope_id.get().is_some();
      walk::walk_function(self, it, flags);
    }
    fn visit_arrow_function_expression(&mut self, it: &ArrowFunctionExpression<'a>) {
      self.0 |= it.scope_id.get().is_some();
      walk::walk_arrow_function_expression(self, it);
    }
    fn visit_block_statement(&mut self, it: &BlockStatement<'a>) {
      self.0 |= it.scope_id.get().is_some();
      walk::walk_block_statement(self, it);
    }
  }
  let mut cells = Cells::default();
  cells.visit_expression(e);
  cells.0
}

fn find(program: &Program<'_>, target: &Expression<'_>) -> Option<Span> {
  struct Finder<'t, 'a> {
    target: &'t Expression<'a>,
    found: Option<Span>,
    /// On an optional chain's spine, where a link at or past a `?.` is an
    /// expression of its own in the IR (`OptChain`).
    spine: bool,
  }
  /// `node`, a link inside a chain, equals the chain `target` wraps.
  fn same_link(target: &ChainElement<'_>, node: &Expression<'_>) -> bool {
    match (target, node) {
      (ChainElement::CallExpression(t), Expression::CallExpression(n)) => (**t).content_eq(&**n),
      (ChainElement::StaticMemberExpression(t), Expression::StaticMemberExpression(n)) => {
        (**t).content_eq(&**n)
      },
      (ChainElement::ComputedMemberExpression(t), Expression::ComputedMemberExpression(n)) => {
        (**t).content_eq(&**n)
      },
      (ChainElement::PrivateFieldExpression(t), Expression::PrivateFieldExpression(n)) => {
        (**t).content_eq(&**n)
      },
      (ChainElement::TSNonNullExpression(t), Expression::TSNonNullExpression(n)) => {
        (**t).content_eq(&**n)
      },
      _ => false,
    }
  }
  impl<'a> Visit<'a> for Finder<'_, '_> {
    fn visit_expression(&mut self, it: &Expression<'a>) {
      if self.found.is_some() {
        return;
      }
      let saved = self.spine;
      let link = matches!(
        it,
        Expression::CallExpression(_)
          | Expression::StaticMemberExpression(_)
          | Expression::ComputedMemberExpression(_)
          | Expression::PrivateFieldExpression(_)
          | Expression::TSNonNullExpression(_)
      );
      if !link {
        self.spine = false;
      }
      let found = if std::mem::discriminant(it) == std::mem::discriminant(self.target) {
        it.content_eq(self.target)
      } else if let Expression::ChainExpression(chain) = self.target {
        self.spine && crate::print_oxc::chain_has_optional(it) && same_link(&chain.expression, it)
      } else {
        false
      };
      if found {
        self.found = Some(it.span());
      } else {
        walk::walk_expression(self, it);
      }
      self.spine = saved;
    }

    fn visit_chain_expression(&mut self, it: &ChainExpression<'a>) {
      let saved = std::mem::replace(&mut self.spine, true);
      walk::walk_chain_expression(self, it);
      self.spine = saved;
    }

    // A member in an update operand or in a pattern is an expression in
    // the IR (`Pat::Expr`); a plain assignment's target is not (its object
    // is).
    fn visit_simple_assignment_target(&mut self, it: &SimpleAssignmentTarget<'a>) {
      if self.found.is_some() {
        return;
      }
      if let Some(member) = it.as_member_expression()
        && matches!(
          self.target,
          Expression::StaticMemberExpression(_)
            | Expression::ComputedMemberExpression(_)
            | Expression::PrivateFieldExpression(_)
        )
        && self.target.to_member_expression().content_eq(member)
      {
        self.found = Some(member.span());
        return;
      }
      walk::walk_simple_assignment_target(self, it);
    }

    // An update operand is an expression in the IR, identifiers included.
    fn visit_update_expression(&mut self, it: &UpdateExpression<'a>) {
      if self.found.is_some() {
        return;
      }
      if let SimpleAssignmentTarget::AssignmentTargetIdentifier(id) = &it.argument
        && let Expression::Identifier(target) = self.target
        && (**target).content_eq(&**id)
      {
        self.found = Some(id.span);
        return;
      }
      self.visit_simple_assignment_target(&it.argument);
    }

    fn visit_assignment_expression(&mut self, it: &AssignmentExpression<'a>) {
      match it.left.as_member_expression() {
        Some(member) => walk::walk_member_expression(self, member),
        None => self.visit_assignment_target(&it.left),
      }
      self.visit_expression(&it.right);
    }

    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
      let saved = self.spine;
      self.visit_expression(&it.callee);
      self.spine = false;
      self.visit_arguments(&it.arguments);
      self.spine = saved;
    }

    fn visit_computed_member_expression(&mut self, it: &ComputedMemberExpression<'a>) {
      let saved = self.spine;
      self.visit_expression(&it.object);
      self.spine = false;
      self.visit_expression(&it.expression);
      self.spine = saved;
    }

    // Destructuring keys are `PropName`s in the IR, not expressions.
    fn visit_binding_property(&mut self, it: &BindingProperty<'a>) {
      if it.computed {
        self.visit_property_key(&it.key);
      }
      self.visit_binding_pattern(&it.value);
    }

    fn visit_assignment_target_property_property(
      &mut self,
      it: &AssignmentTargetPropertyProperty<'a>,
    ) {
      if it.computed {
        self.visit_property_key(&it.name);
      }
      self.visit_assignment_target_maybe_default(&it.binding);
    }

    // A shorthand's name and a non-computed key are not expressions in the
    // IR (`Prop::Shorthand`, `PropName`).
    fn visit_object_property(&mut self, it: &ObjectProperty<'a>) {
      if it.shorthand {
        return;
      }
      if it.computed {
        self.visit_property_key(&it.key);
      }
      self.visit_expression(&it.value);
    }

    // SWC's order: a class body before its heritage, a field's key and
    // value before its decorators; types are not visited (`noop_visit_type`).
    fn visit_class(&mut self, it: &Class<'a>) {
      for decorator in &it.decorators {
        self.visit_decorator(decorator);
      }
      self.visit_class_body(&it.body);
      if let Some(heritage) = &it.heritage {
        self.visit_expression(&heritage.expression);
      }
    }

    fn visit_property_definition(&mut self, it: &PropertyDefinition<'a>) {
      if it.computed {
        self.visit_property_key(&it.key);
      }
      if let Some(value) = &it.value {
        self.visit_expression(value);
      }
      for decorator in &it.decorators {
        self.visit_decorator(decorator);
      }
    }

    fn visit_accessor_property(&mut self, it: &AccessorProperty<'a>) {
      if it.computed {
        self.visit_property_key(&it.key);
      }
      if let Some(value) = &it.value {
        self.visit_expression(value);
      }
      for decorator in &it.decorators {
        self.visit_decorator(decorator);
      }
    }

    // A method's decorators are its function's in the IR, visited after
    // the key and the parameters.
    fn visit_method_definition(&mut self, it: &MethodDefinition<'a>) {
      if it.computed {
        self.visit_property_key(&it.key);
      }
      self.visit_formal_parameters(&it.value.params);
      for decorator in &it.decorators {
        self.visit_decorator(decorator);
      }
      if let Some(body) = &it.value.body {
        self.visit_function_body(body);
      }
    }

    fn visit_ts_type(&mut self, _: &TSType<'a>) {}

    fn visit_ts_type_annotation(&mut self, _: &TSTypeAnnotation<'a>) {}

    fn visit_ts_type_parameter_declaration(&mut self, _: &TSTypeParameterDeclaration<'a>) {}

    fn visit_ts_type_parameter_instantiation(&mut self, _: &TSTypeParameterInstantiation<'a>) {}

    fn visit_ts_interface_declaration(&mut self, _: &TSInterfaceDeclaration<'a>) {}

    fn visit_ts_type_alias_declaration(&mut self, _: &TSTypeAliasDeclaration<'a>) {}
  }
  let mut finder = Finder {
    target,
    found: None,
    spine: false,
  };
  finder.visit_program(program);
  finder.found
}

/// `Cleaner`: binding annotations dropped from the target.
struct Cleaner;

impl<'a> VisitMut<'a> for Cleaner {
  fn visit_formal_parameter(&mut self, it: &mut FormalParameter<'a>) {
    if it.pattern.is_binding_identifier() {
      it.type_annotation = None;
    }
    walk_mut::walk_formal_parameter(self, it);
  }

  fn visit_variable_declarator(&mut self, it: &mut VariableDeclarator<'a>) {
    if it.id.is_binding_identifier() {
      it.type_annotation = None;
    }
    walk_mut::walk_variable_declarator(self, it);
  }

  fn visit_catch_parameter(&mut self, it: &mut CatchParameter<'a>) {
    if it.pattern.is_binding_identifier() {
      it.type_annotation = None;
    }
    walk_mut::walk_catch_parameter(self, it);
  }
}

/// Removes TypeScript-only syntax for structural matching (the port of
/// `stylex-diagnostics/src/strip_types.rs`): type assertions, `!`,
/// instantiation and type arguments, annotations, type parameters,
/// `implements`, `abstract`, bodiless and abstract members, index
/// signatures and `declare` fields. Parameter properties become plain
/// parameters, and `this.x = x` plus the instance field initializers go
/// into the constructor after `super(...)`.
pub fn strip_types<'a>(allocator: &'a Allocator, program: &mut Program<'a>) {
  StripTypes {
    ast: AstBuilder::new(allocator),
    alloc: allocator,
    in_class_prop: false,
    init: Vec::new(),
  }
  .visit_program(program);
}

struct StripTypes<'a> {
  ast: AstBuilder<'a>,
  alloc: &'a Allocator,
  in_class_prop: bool,
  init: Vec<Expression<'a>>,
}

impl<'a> StripTypes<'a> {
  fn assign_to_this(
    &self,
    span: Span,
    target: SimpleAssignmentTarget<'a>,
    value: Expression<'a>,
  ) -> Expression<'a> {
    Expression::new_assignment_expression(
      span,
      oxc_syntax::operator::AssignmentOperator::Assign,
      AssignmentTarget::from(target),
      value,
      &self.ast,
    )
  }

  fn this_member(
    &self,
    key: &PropertyKey<'a>,
    computed: bool,
  ) -> Option<SimpleAssignmentTarget<'a>> {
    let this = Expression::new_this_expression(SPAN, &self.ast);
    Some(SimpleAssignmentTarget::from(match key {
      PropertyKey::StaticIdentifier(name) if !computed => {
        MemberExpression::new_static_member_expression(
          SPAN,
          this,
          (**name).clone_in(self.alloc),
          false,
          &self.ast,
        )
      },
      PropertyKey::PrivateIdentifier(name) => MemberExpression::new_private_field_expression(
        SPAN,
        this,
        (**name).clone_in(self.alloc),
        false,
        &self.ast,
      ),
      key => {
        let expr = key.as_expression()?.clone_in(self.alloc);
        MemberExpression::new_computed_member_expression(SPAN, this, expr, false, &self.ast)
      },
    }))
  }
}

fn unwrap_ts<'a>(e: &mut Expression<'a>, allocator: &'a Allocator) {
  loop {
    let inner = match e {
      Expression::TSAsExpression(x) => x.expression.take_in(&allocator),
      Expression::TSSatisfiesExpression(x) => x.expression.take_in(&allocator),
      Expression::TSNonNullExpression(x) => x.expression.take_in(&allocator),
      Expression::TSTypeAssertion(x) => x.expression.take_in(&allocator),
      Expression::TSInstantiationExpression(x) => x.expression.take_in(&allocator),
      _ => break,
    };
    *e = inner;
  }
}

impl<'a> VisitMut<'a> for StripTypes<'a> {
  fn visit_expression(&mut self, it: &mut Expression<'a>) {
    unwrap_ts(it, self.alloc);
    walk_mut::walk_expression(self, it);
  }

  // `a?.b!` keeps its chain without the assertion.
  fn visit_chain_expression(&mut self, it: &mut ChainExpression<'a>) {
    while let ChainElement::TSNonNullExpression(non_null) = &mut it.expression {
      let mut inner = non_null.expression.take_in(&self.alloc);
      unwrap_ts(&mut inner, self.alloc);
      let span = inner.span();
      it.expression = match inner {
        Expression::CallExpression(call) => ChainElement::CallExpression(call),
        member if member.is_member_expression() => {
          ChainElement::from(member.into_member_expression())
        },
        other => {
          // Not a chain link: leave the assertion.
          non_null.expression = other;
          break;
        },
      };
      // The chain ends where its last link does.
      it.span = span;
    }
    walk_mut::walk_chain_expression(self, it);
  }

  fn visit_simple_assignment_target(&mut self, it: &mut SimpleAssignmentTarget<'a>) {
    loop {
      let inner = match it {
        SimpleAssignmentTarget::TSAsExpression(x) => &mut x.expression,
        SimpleAssignmentTarget::TSSatisfiesExpression(x) => &mut x.expression,
        SimpleAssignmentTarget::TSNonNullExpression(x) => &mut x.expression,
        SimpleAssignmentTarget::TSTypeAssertion(x) => &mut x.expression,
        _ => break,
      };
      let mut taken = inner.take_in(&self.alloc);
      unwrap_ts(&mut taken, self.alloc);
      if taken.is_member_expression() {
        *it = SimpleAssignmentTarget::from(taken.into_member_expression());
      } else if let Expression::Identifier(id) = taken {
        *it = SimpleAssignmentTarget::AssignmentTargetIdentifier(id);
      } else {
        *inner = taken;
        break;
      }
    }
    walk_mut::walk_simple_assignment_target(self, it);
  }

  fn visit_formal_parameter(&mut self, it: &mut FormalParameter<'a>) {
    it.type_annotation = None;
    it.optional = false;
    walk_mut::walk_formal_parameter(self, it);
  }

  fn visit_formal_parameter_rest(&mut self, it: &mut FormalParameterRest<'a>) {
    it.type_annotation = None;
    walk_mut::walk_formal_parameter_rest(self, it);
  }

  fn visit_variable_declarator(&mut self, it: &mut VariableDeclarator<'a>) {
    it.type_annotation = None;
    walk_mut::walk_variable_declarator(self, it);
  }

  fn visit_catch_parameter(&mut self, it: &mut CatchParameter<'a>) {
    it.type_annotation = None;
    walk_mut::walk_catch_parameter(self, it);
  }

  fn visit_function(&mut self, it: &mut Function<'a>, flags: ScopeFlags) {
    it.this_param = None;
    it.type_parameters = None;
    it.return_type = None;
    walk_mut::walk_function(self, it, flags);
  }

  fn visit_arrow_function_expression(&mut self, it: &mut ArrowFunctionExpression<'a>) {
    it.type_parameters = None;
    it.return_type = None;
    walk_mut::walk_arrow_function_expression(self, it);
  }

  fn visit_call_expression(&mut self, it: &mut CallExpression<'a>) {
    it.type_arguments = None;
    walk_mut::walk_call_expression(self, it);
  }

  fn visit_new_expression(&mut self, it: &mut NewExpression<'a>) {
    it.type_arguments = None;
    walk_mut::walk_new_expression(self, it);
  }

  fn visit_tagged_template_expression(&mut self, it: &mut TaggedTemplateExpression<'a>) {
    it.type_arguments = None;
    walk_mut::walk_tagged_template_expression(self, it);
  }

  fn visit_jsx_opening_element(&mut self, it: &mut JSXOpeningElement<'a>) {
    it.type_arguments = None;
    walk_mut::walk_jsx_opening_element(self, it);
  }

  fn visit_property_definition(&mut self, it: &mut PropertyDefinition<'a>) {
    it.type_annotation = None;
    walk_mut::walk_property_definition(self, it);
  }

  fn visit_accessor_property(&mut self, it: &mut AccessorProperty<'a>) {
    it.type_annotation = None;
    walk_mut::walk_accessor_property(self, it);
  }

  fn visit_class(&mut self, it: &mut Class<'a>) {
    it.implements.clear();
    it.r#abstract = false;
    it.type_parameters = None;
    if let Some(heritage) = &mut it.heritage {
      heritage.type_arguments = None;
    }
    walk_mut::walk_class(self, it);
  }

  fn visit_class_body(&mut self, it: &mut ClassBody<'a>) {
    let saved = (
      std::mem::take(&mut self.in_class_prop),
      std::mem::take(&mut self.init),
    );
    it.body.retain(|member| match member {
      ClassElement::TSIndexSignature(_) => false,
      ClassElement::MethodDefinition(m) => {
        m.r#type != MethodDefinitionType::TSAbstractMethodDefinition && m.value.body.is_some()
      },
      ClassElement::PropertyDefinition(p) => {
        !p.declare && p.r#type != PropertyDefinitionType::TSAbstractPropertyDefinition
      },
      ClassElement::AccessorProperty(a) => {
        a.r#type != AccessorPropertyType::TSAbstractAccessorProperty
      },
      _ => true,
    });
    walk_mut::walk_class_body(self, it);
    let in_class_prop = std::mem::replace(&mut self.in_class_prop, saved.0);
    let mut init = std::mem::replace(&mut self.init, saved.1);
    if !in_class_prop {
      return;
    }
    let mut constructor = None;
    for (index, member) in it.body.iter_mut().enumerate() {
      match member {
        ClassElement::MethodDefinition(m) if m.kind == MethodDefinitionKind::Constructor => {
          constructor = Some(index);
        },
        ClassElement::PropertyDefinition(p) if !p.r#static && p.value.is_some() => {
          if let Some(target) = self.this_member(&p.key, p.computed) {
            let value = p.value.take().expect("a value");
            init.push(self.assign_to_this(p.span, target, value));
          }
        },
        _ => {},
      }
    }
    if let Some(index) = constructor
      && let ClassElement::MethodDefinition(m) = &mut it.body[index]
      && let Some(body) = &mut m.value.body
      && !init.is_empty()
    {
      let at = body
        .statements
        .iter()
        .position(|s| {
          matches!(s, Statement::ExpressionStatement(e)
            if matches!(&e.expression, Expression::CallExpression(c) if matches!(c.callee, Expression::Super(_))))
        })
        .map_or(0, |i| i + 1);
      for (offset, expr) in init.into_iter().enumerate() {
        body.statements.insert(
          at + offset,
          Statement::new_expression_statement(SPAN, expr, &self.ast),
        );
      }
    }
  }

  fn visit_method_definition(&mut self, it: &mut MethodDefinition<'a>) {
    if it.kind == MethodDefinitionKind::Constructor {
      for param in it.value.params.items.iter_mut() {
        if !param.has_modifier() {
          continue;
        }
        let ident = match &param.pattern {
          BindingPattern::BindingIdentifier(id) => Some((**id).clone()),
          BindingPattern::AssignmentPattern(a) => match &a.left {
            BindingPattern::BindingIdentifier(id) => Some((**id).clone()),
            _ => None,
          },
          _ => None,
        };
        let Some(ident) = ident else {
          continue;
        };
        param.accessibility = None;
        param.readonly = false;
        param.r#override = false;
        self.in_class_prop = true;
        let target = SimpleAssignmentTarget::from(MemberExpression::new_static_member_expression(
          SPAN,
          Expression::new_this_expression(SPAN, &self.ast),
          IdentifierName::new(ident.span, ident.name, &self.ast),
          false,
          &self.ast,
        ));
        let value = Expression::new_identifier(ident.span, ident.name, &self.ast);
        let assign = self.assign_to_this(SPAN, target, value);
        self.init.push(assign);
      }
    }
    walk_mut::walk_method_definition(self, it);
  }
}

/// `TplConverter`: `"a".concat(b, c)` becomes `` `a${b}${c}` `` and a
/// template without expressions a string, at every expression.
pub fn convert_templates<'a>(allocator: &'a Allocator, program: &mut Program<'a>) {
  TemplateConverter {
    ast: AstBuilder::new(allocator),
    alloc: allocator,
  }
  .visit_program(program);
}

struct TemplateConverter<'a> {
  ast: AstBuilder<'a>,
  alloc: &'a Allocator,
}

impl<'a> TemplateConverter<'a> {
  fn concat_to_template(&self, e: &Expression<'a>) -> Option<Expression<'a>> {
    let Expression::CallExpression(call) = e else {
      return None;
    };
    let Expression::StaticMemberExpression(member) = &call.callee else {
      return None;
    };
    if member.property.name != "concat" {
      return None;
    }
    let Expression::StringLiteral(base) = &member.object else {
      return None;
    };
    let alloc = self.alloc;
    let mut quasis = oxc_allocator::Vec::new_in(&alloc);
    let mut exprs = oxc_allocator::Vec::new_in(&alloc);
    // `extract_str_lit_ref` reads the value; a lone surrogate has none.
    let base_text: &'a str = alloc.alloc_str(base.value.as_str()?);
    quasis.push(TemplateElement::new(
      SPAN,
      TemplateElementValue {
        raw: base_text.into(),
        cooked: Some(base_text.into()),
      },
      false,
      &self.ast,
    ));
    let last = call.arguments.len().saturating_sub(1);
    for (i, arg) in call.arguments.iter().enumerate() {
      if arg.is_spread() {
        continue;
      }
      exprs.push(arg.to_expression().clone_in(alloc));
      quasis.push(TemplateElement::new(
        SPAN,
        TemplateElementValue {
          raw: "".into(),
          cooked: Some("".into()),
        },
        i == last,
        &self.ast,
      ));
    }
    Some(Expression::new_template_literal(
      SPAN, quasis, exprs, &self.ast,
    ))
  }
}

impl<'a> VisitMut<'a> for TemplateConverter<'a> {
  fn visit_expression(&mut self, it: &mut Expression<'a>) {
    if let Some(template) = self.concat_to_template(it) {
      *it = template;
    }
    if let Expression::TemplateLiteral(t) = it
      && t.expressions.is_empty()
      && t.quasis.len() == 1
      && let Some(cooked) = t.quasis[0].value.cooked
    {
      *it = Expression::new_string_literal(SPAN, cooked, None, &self.ast);
    }
    walk_mut::walk_expression(self, it);
  }
}
