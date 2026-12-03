//! SWC's TypeScript namespace lookup, run on the oxc AST.
//!
//! A port of `swc_ecma_transforms_base` 51.0.1, `resolver/typescript.rs` and
//! `resolver/typescript/bindings.rs` (Apache-2.0). SWC runs it on the module
//! after its lexical walk when the walk's facts say it can change a context
//! (`NamespaceLookupState::needs_lookup`); the binder collects the same facts
//! (`resolver::NamespaceLookupFacts`). The pass completes lookups the lexical
//! walk cannot make: members exported from another body of a merged
//! namespace, exported names seen from nested bodies, and `import x = ...`
//! aliases that have no value meaning.
//!
//! SWC walks its AST and rewrites identifier contexts in place. This walk
//! visits the oxc nodes that the lowering turns into the IR identifiers SWC's
//! pass visits, in the same reference spaces, and rewrites the binder's
//! context map (keyed by span start). Contexts are compared only for
//! equality, and only the empty and unresolved contexts are special.

use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use oxc_syntax::scope::ScopeFlags;
use rustc_hash::FxHashMap;

use super::resolver::NamespaceLookupFacts;
use super::ts_bindings::{
  self, Id, TsBindings, TsContainerId, TsNamespaceBodyId, TsReferenceSpace,
};
use crate::ctxt::Ctxt;

/// `typescript::resolve`: completes the contexts in `idents` for `program`.
pub(super) fn resolve(
  program: &Program<'_>,
  idents: &mut FxHashMap<u32, Ctxt>,
  facts: NamespaceLookupFacts,
) {
  let bindings = if facts.collect_type_scopes {
    ts_bindings::collect(program, idents, true)
  } else {
    ts_bindings::collect(program, idents, false).with_lexical_scopes(facts.scopes)
  }
  .with_namespace_aliases();
  // Complete alias roots before caching their meanings for value fallback.
  let mut alias_fallbacks = FxHashMap::default();
  for alias in bindings.aliases() {
    if !bindings.alias_has_value(alias) {
      let id = bindings.declaration(bindings.alias(alias).declaration);
      let fallback = facts
        .alias_fallbacks
        .get(id)
        .copied()
        .unwrap_or(Ctxt::UNRESOLVED);
      alias_fallbacks.insert(id.clone(), fallback);
    }
  }
  let mut resolver = NamespaceResolver {
    bindings,
    alias_fallbacks,
    bodies: Vec::new(),
    enum_container: None,
    space: TsReferenceSpace::Value,
    idents,
  };
  resolver.visit_program(program);
}

struct NamespaceResolver<'m> {
  bindings: TsBindings,
  alias_fallbacks: FxHashMap<Id, Ctxt>,
  bodies: Vec<TsNamespaceBodyId>,
  enum_container: Option<TsContainerId>,
  space: TsReferenceSpace,
  idents: &'m mut FxHashMap<u32, Ctxt>,
}

fn lowercase_start(name: &str) -> bool {
  name.starts_with(|c: char| c.is_ascii_lowercase())
}

impl NamespaceResolver<'_> {
  fn with_space(&mut self, space: TsReferenceSpace, f: impl FnOnce(&mut Self)) {
    let previous = std::mem::replace(&mut self.space, space);
    f(self);
    self.space = previous;
  }

  /// `NamespaceResolver::ident` for the IR identifier lowered from the node
  /// at `start` named `name`.
  fn ident(&mut self, name: &str, start: u32) {
    let Some(&before) = self.idents.get(&start) else {
      return;
    };
    if before == Ctxt::EMPTY {
      return;
    }
    let mut ctxt = before;
    if self.space == TsReferenceSpace::Value && !self.alias_fallbacks.is_empty() {
      while let Some(fallback) = self.alias_fallbacks.get(&(name.to_owned(), ctxt)) {
        ctxt = *fallback;
      }
    }
    if !self.bodies.is_empty() {
      let enum_member = ctxt == Ctxt::UNRESOLVED
        && self.enum_container.is_some_and(|container| {
          self
            .bindings
            .named_member(container, name)
            .is_some_and(|member| self.bindings.member(member).is_enum_member())
        });
      if !enum_member
        && let Some(target) =
          self
            .bindings
            .namespace_reference(name, ctxt, &self.bodies, self.space)
      {
        ctxt = target.1;
      }
    }
    if ctxt != before {
      self.idents.insert(start, ctxt);
    }
  }

  fn computed_key(&mut self, key: &Expression<'_>) {
    // Signature keys look up values, but are erased together with the type.
    self.with_space(TsReferenceSpace::TypeQuery, |s| s.visit_expression(key));
  }

  /// A computed key in a binding pattern (`visit_mut_computed_prop_name`).
  fn computed(&mut self, key: &PropertyKey<'_>) {
    if let Some(expr) = key.as_expression() {
      if self.space == TsReferenceSpace::Any {
        self.computed_key(expr);
      } else {
        self.visit_expression(expr);
      }
    }
  }

  fn namespace_body(&mut self, body: &TSNamespaceDeclarationBody<'_>) {
    // By identity: this walk visits a class body before its heritage, the
    // collection walk in source order.
    let current = self
      .bindings
      .namespace_body(oxc_span::GetSpan::span(body).start)
      .expect("every namespace body was collected");
    self.bodies.push(current);
    match body {
      TSNamespaceDeclarationBody::TSModuleBlock(block) => self.visit_ts_module_block(block),
      TSNamespaceDeclarationBody::TSNamespaceDeclaration(inner) => self.namespace_body(&inner.body),
    }
    self.bodies.pop();
  }

  // Binding positions (`BindingResolver`): names keep their declaration
  // contexts; annotations, defaults and computed keys are completed.

  fn binding(&mut self, pat: &BindingPattern<'_>) {
    match pat {
      BindingPattern::BindingIdentifier(_) => {},
      BindingPattern::ObjectPattern(o) => {
        for prop in &o.properties {
          if prop.computed {
            self.computed(&prop.key);
          }
          self.binding(&prop.value);
        }
        if let Some(rest) = &o.rest {
          self.binding(&rest.argument);
        }
      },
      BindingPattern::ArrayPattern(a) => {
        for el in a.elements.iter().flatten() {
          self.binding(el);
        }
        if let Some(rest) = &a.rest {
          self.binding(&rest.argument);
        }
      },
      BindingPattern::AssignmentPattern(a) => {
        self.binding(&a.left);
        self.visit_expression(&a.right);
      },
    }
  }

  fn params(&mut self, params: &FormalParameters<'_>) {
    for item in &params.items {
      self.visit_decorators(&item.decorators);
      self.binding(&item.pattern);
      if let Some(ann) = &item.type_annotation {
        self.visit_ts_type_annotation(ann);
      }
      if let Some(init) = &item.initializer {
        self.visit_expression(init);
      }
    }
    if let Some(rest) = &params.rest {
      self.visit_decorators(&rest.decorators);
      self.binding(&rest.rest.argument);
      if let Some(ann) = &rest.type_annotation {
        self.visit_ts_type_annotation(ann);
      }
    }
  }

  /// Signature parameters (`TsFnParam`): any meaning, as bindings.
  fn fn_params(&mut self, this: Option<&TSThisParameter<'_>>, params: &FormalParameters<'_>) {
    self.with_space(TsReferenceSpace::Any, |s| {
      if let Some(this) = this
        && let Some(ann) = &this.type_annotation
      {
        s.visit_ts_type_annotation(ann);
      }
      for item in &params.items {
        s.binding(&item.pattern);
        if let Some(ann) = &item.type_annotation {
          s.visit_ts_type_annotation(ann);
        }
      }
      if let Some(rest) = &params.rest {
        s.binding(&rest.rest.argument);
        if let Some(ann) = &rest.type_annotation {
          s.visit_ts_type_annotation(ann);
        }
      }
    });
  }

  /// A type name the IR keeps as an expression (`implements`, `extends`):
  /// identifiers in the current space, no namespace step for qualifiers.
  fn type_name_expr(&mut self, name: &TSTypeName<'_>) {
    match name {
      TSTypeName::IdentifierReference(id) => self.ident(id.name.as_str(), id.span.start),
      TSTypeName::QualifiedName(q) => self.type_name_expr(&q.left),
      TSTypeName::ThisExpression(_) => {},
    }
  }

  fn type_params(&mut self, params: Option<&TSTypeParameterDeclaration<'_>>) {
    if let Some(params) = params {
      for p in &params.params {
        self.visit_ts_type_parameter(p);
      }
    }
  }
}

impl<'a> Visit<'a> for NamespaceResolver<'_> {
  fn visit_expression(&mut self, it: &Expression<'a>) {
    stylex_stack::maybe_grow(64 * 1024, 1024 * 1024, || walk::walk_expression(self, it));
  }

  fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
    self.ident(it.name.as_str(), it.span.start);
  }

  fn visit_binding_identifier(&mut self, _: &BindingIdentifier<'a>) {}

  fn visit_label_identifier(&mut self, _: &LabelIdentifier<'a>) {}

  fn visit_import_declaration(&mut self, _: &ImportDeclaration<'a>) {}

  fn visit_labeled_statement(&mut self, it: &LabeledStatement<'a>) {
    self.visit_statement(&it.body);
  }

  fn visit_break_statement(&mut self, _: &BreakStatement<'a>) {}

  fn visit_continue_statement(&mut self, _: &ContinueStatement<'a>) {}

  fn visit_variable_declarator(&mut self, it: &VariableDeclarator<'a>) {
    self.binding(&it.id);
    if let Some(ann) = &it.type_annotation {
      self.visit_ts_type_annotation(ann);
    }
    if let Some(init) = &it.init {
      self.visit_expression(init);
    }
  }

  fn visit_catch_clause(&mut self, it: &CatchClause<'a>) {
    if let Some(param) = &it.param {
      self.binding(&param.pattern);
      if let Some(ann) = &param.type_annotation {
        self.visit_ts_type_annotation(ann);
      }
    }
    self.visit_block_statement(&it.body);
  }

  fn visit_function(&mut self, it: &Function<'a>, _: ScopeFlags) {
    // SWC's order: params, (decorators), body, type params, return type.
    if let Some(this) = &it.this_param
      && let Some(ann) = &this.type_annotation
    {
      self.visit_ts_type_annotation(ann);
    }
    self.params(&it.params);
    if let Some(body) = &it.body {
      self.visit_function_body(body);
    }
    self.type_params(it.type_parameters.as_deref());
    if let Some(ret) = &it.return_type {
      self.visit_ts_type_annotation(ret);
    }
  }

  fn visit_arrow_function_expression(&mut self, it: &ArrowFunctionExpression<'a>) {
    self.params(&it.params);
    match &it.body {
      ArrowFunctionBody::FunctionBody(body) => self.visit_function_body(body),
      body => self.visit_expression(body.to_expression()),
    }
    self.type_params(it.type_parameters.as_deref());
    if let Some(ret) = &it.return_type {
      self.visit_ts_type_annotation(ret);
    }
  }

  fn visit_class(&mut self, it: &Class<'a>) {
    self.visit_decorators(&it.decorators);
    self.visit_class_body(&it.body);
    if let Some(heritage) = &it.heritage {
      self.visit_expression(&heritage.expression);
    }
    for implements in &it.implements {
      self.with_space(TsReferenceSpace::Type, |s| {
        s.type_name_expr(&implements.expression);
        if let Some(args) = &implements.type_arguments {
          s.visit_ts_type_parameter_instantiation(args);
        }
      });
    }
    self.type_params(it.type_parameters.as_deref());
    if let Some(heritage) = &it.heritage
      && let Some(args) = &heritage.type_arguments
    {
      self.visit_ts_type_parameter_instantiation(args);
    }
  }

  fn visit_method_definition(&mut self, it: &MethodDefinition<'a>) {
    self.visit_decorators(&it.decorators);
    if it.computed
      && let Some(key) = it.key.as_expression()
    {
      self.visit_expression(key);
    }
    if it.kind == MethodDefinitionKind::Constructor {
      // A constructor's parameters may be parameter properties; all are
      // bindings with decorators.
      self.params(&it.value.params);
      if let Some(body) = &it.value.body {
        self.visit_function_body(body);
      }
      return;
    }
    self.visit_function(&it.value, ScopeFlags::empty());
  }

  fn visit_ts_interface_declaration(&mut self, it: &TSInterfaceDeclaration<'a>) {
    self.type_params(it.type_parameters.as_deref());
    for heritage in &it.extends {
      self.with_space(TsReferenceSpace::Type, |s| {
        s.type_name_expr(&heritage.type_name);
        if let Some(args) = &heritage.type_arguments {
          s.visit_ts_type_parameter_instantiation(args);
        }
      });
    }
    for sig in &it.body.body {
      self.visit_ts_signature(sig);
    }
  }

  fn visit_ts_type_alias_declaration(&mut self, it: &TSTypeAliasDeclaration<'a>) {
    self.type_params(it.type_parameters.as_deref());
    self.visit_ts_type(&it.type_annotation);
  }

  fn visit_ts_type_parameter(&mut self, it: &TSTypeParameter<'a>) {
    if let Some(c) = &it.constraint {
      self.visit_ts_type(c);
    }
    if let Some(d) = &it.default {
      self.visit_ts_type(d);
    }
  }

  fn visit_ts_module_block(&mut self, it: &TSModuleBlock<'a>) {
    for stmt in &it.body {
      self.visit_statement(stmt);
    }
  }

  fn visit_ts_namespace_declaration(&mut self, it: &TSNamespaceDeclaration<'a>) {
    self.namespace_body(&it.body);
  }

  fn visit_ts_external_module_declaration(&mut self, it: &TSExternalModuleDeclaration<'a>) {
    if let Some(body) = &it.body {
      self.visit_ts_module_block(body);
    }
  }

  fn visit_ts_global_declaration(&mut self, it: &TSGlobalDeclaration<'a>) {
    self.visit_ts_module_block(&it.body);
  }

  fn visit_ts_enum_declaration(&mut self, it: &TSEnumDeclaration<'a>) {
    let previous = self.enum_container;
    let id = (
      it.id.name.to_string(),
      self
        .idents
        .get(&it.id.span.start)
        .copied()
        .unwrap_or_default(),
    );
    self.enum_container = self.bindings.container(&id);
    for member in &it.body.members {
      if let Some(init) = &member.initializer {
        self.visit_expression(init);
      }
    }
    self.enum_container = previous;
  }

  fn visit_ts_type(&mut self, it: &TSType<'a>) {
    self.with_space(TsReferenceSpace::Type, |s| walk::walk_ts_type(s, it));
  }

  fn visit_ts_type_query(&mut self, it: &TSTypeQuery<'a>) {
    self.with_space(TsReferenceSpace::TypeQuery, |s| match &it.expr_name {
      TSTypeQueryExprName::TSImportType(import) => s.visit_ts_import_type(import),
      name => s.visit_ts_type_name(name.to_ts_type_name()),
    });
    if let Some(args) = &it.type_arguments {
      self.visit_ts_type_parameter_instantiation(args);
    }
  }

  fn visit_ts_type_name(&mut self, it: &TSTypeName<'a>) {
    match it {
      TSTypeName::IdentifierReference(id) => self.ident(id.name.as_str(), id.span.start),
      TSTypeName::ThisExpression(this) => self.ident("this", this.span.start),
      TSTypeName::QualifiedName(q) => self.qualified_name(q),
    }
  }

  fn visit_ts_import_type(&mut self, it: &TSImportType<'a>) {
    if let Some(options) = &it.options {
      self.visit_object_expression(options);
    }
    if let Some(args) = &it.type_arguments {
      self.visit_ts_type_parameter_instantiation(args);
    }
  }

  fn visit_ts_type_predicate(&mut self, it: &TSTypePredicate<'a>) {
    if let TSTypePredicateName::Identifier(id) = &it.parameter_name {
      self.ident(id.name.as_str(), id.span.start);
    }
    if let Some(ann) = &it.type_annotation {
      self.visit_ts_type_annotation(ann);
    }
  }

  fn visit_ts_mapped_type(&mut self, it: &TSMappedType<'a>) {
    self.visit_ts_type(&it.constraint);
    if let Some(name_type) = &it.name_type {
      self.visit_ts_type(name_type);
    }
    if let Some(ty) = &it.type_annotation {
      self.visit_ts_type(ty);
    }
  }

  fn visit_ts_infer_type(&mut self, it: &TSInferType<'a>) {
    self.visit_ts_type_parameter(&it.type_parameter);
  }

  fn visit_ts_function_type(&mut self, it: &TSFunctionType<'a>) {
    self.fn_params(it.this_param.as_deref(), &it.params);
    self.visit_ts_type_annotation(&it.return_type);
    self.type_params(it.type_parameters.as_deref());
  }

  fn visit_ts_constructor_type(&mut self, it: &TSConstructorType<'a>) {
    self.fn_params(None, &it.params);
    self.type_params(it.type_parameters.as_deref());
    self.visit_ts_type_annotation(&it.return_type);
  }

  fn visit_ts_call_signature_declaration(&mut self, it: &TSCallSignatureDeclaration<'a>) {
    self.fn_params(it.this_param.as_deref(), &it.params);
    if let Some(ret) = &it.return_type {
      self.visit_ts_type_annotation(ret);
    }
    self.type_params(it.type_parameters.as_deref());
  }

  fn visit_ts_construct_signature_declaration(&mut self, it: &TSConstructSignatureDeclaration<'a>) {
    self.fn_params(None, &it.params);
    if let Some(ret) = &it.return_type {
      self.visit_ts_type_annotation(ret);
    }
    self.type_params(it.type_parameters.as_deref());
  }

  fn visit_ts_property_signature(&mut self, it: &TSPropertySignature<'a>) {
    if it.computed
      && let Some(key) = it.key.as_expression()
    {
      self.computed_key(key);
    }
    if let Some(ann) = &it.type_annotation {
      self.visit_ts_type_annotation(ann);
    }
  }

  fn visit_ts_method_signature(&mut self, it: &TSMethodSignature<'a>) {
    if it.computed
      && let Some(key) = it.key.as_expression()
    {
      self.computed_key(key);
    }
    match it.kind {
      TSMethodSignatureKind::Get => {
        if let Some(ret) = &it.return_type {
          self.visit_ts_type_annotation(ret);
        }
      },
      TSMethodSignatureKind::Set => self.fn_params(it.this_param.as_deref(), &it.params),
      TSMethodSignatureKind::Method => {
        self.fn_params(it.this_param.as_deref(), &it.params);
        if let Some(ret) = &it.return_type {
          self.visit_ts_type_annotation(ret);
        }
        self.type_params(it.type_parameters.as_deref());
      },
    }
  }

  fn visit_ts_index_signature(&mut self, it: &TSIndexSignature<'a>) {
    self.with_space(TsReferenceSpace::Any, |s| {
      s.visit_ts_type_annotation(&it.parameter.type_annotation);
    });
    self.visit_ts_type_annotation(&it.type_annotation);
  }

  fn visit_ts_import_equals_declaration(&mut self, it: &TSImportEqualsDeclaration<'a>) {
    self.with_space(TsReferenceSpace::Any, |s| match &it.module_reference {
      TSModuleReference::ExternalModuleReference(_) => {},
      TSModuleReference::IdentifierReference(id) => s.ident(id.name.as_str(), id.span.start),
      TSModuleReference::QualifiedName(q) => s.qualified_name(q),
    });
  }

  fn visit_export_named_declaration(&mut self, it: &ExportNamedDeclaration<'a>) {
    for specifier in &it.specifiers {
      self.with_space(TsReferenceSpace::Any, |s| {
        s.module_export_name(&specifier.local)
      });
    }
  }

  fn visit_export_from_declaration(&mut self, it: &ExportFromDeclaration<'a>) {
    for specifier in &it.specifiers {
      self.with_space(TsReferenceSpace::Any, |s| {
        s.module_export_name(&specifier.local)
      });
    }
  }

  fn visit_export_all_declaration(&mut self, it: &ExportAllDeclaration<'a>) {
    if let Some(exported) = &it.exported {
      self.module_export_name(exported);
    }
  }

  fn visit_ts_namespace_export_declaration(&mut self, it: &TSNamespaceExportDeclaration<'a>) {
    self.ident(it.id.name.as_str(), it.id.span.start);
  }

  fn visit_jsx_attribute_name(&mut self, _: &JSXAttributeName<'a>) {}

  fn visit_jsx_element_name(&mut self, it: &JSXElementName<'a>) {
    match it {
      JSXElementName::Identifier(id) => {
        if !lowercase_start(id.name.as_str()) {
          self.ident(id.name.as_str(), id.span.start);
        }
      },
      JSXElementName::IdentifierReference(id) => {
        if !lowercase_start(id.name.as_str()) {
          self.ident(id.name.as_str(), id.span.start);
        }
      },
      JSXElementName::NamespacedName(_) | JSXElementName::ThisExpression(_) => {},
      JSXElementName::MemberExpression(m) => self.visit_jsx_member_expression(m),
    }
  }

  fn visit_jsx_member_expression_object(&mut self, it: &JSXMemberExpressionObject<'a>) {
    match it {
      JSXMemberExpressionObject::IdentifierReference(id) => {
        self.ident(id.name.as_str(), id.span.start)
      },
      JSXMemberExpressionObject::ThisExpression(this) => self.ident("this", this.span.start),
      JSXMemberExpressionObject::MemberExpression(m) => self.visit_jsx_member_expression(m),
    }
  }
}

impl NamespaceResolver<'_> {
  /// `visit_mut_ts_qualified_name`: the left side, as a namespace when the
  /// name is read as a type.
  fn qualified_name(&mut self, q: &TSQualifiedName<'_>) {
    let space = if matches!(self.space, TsReferenceSpace::Type | TsReferenceSpace::Any) {
      TsReferenceSpace::Namespace
    } else {
      self.space
    };
    self.with_space(space, |s| s.visit_ts_type_name(&q.left));
  }

  fn module_export_name(&mut self, name: &ModuleExportName<'_>) {
    match name {
      ModuleExportName::IdentifierName(id) => self.ident(id.name.as_str(), id.span.start),
      ModuleExportName::IdentifierReference(id) => self.ident(id.name.as_str(), id.span.start),
      ModuleExportName::StringLiteral(_) => {},
    }
  }
}
