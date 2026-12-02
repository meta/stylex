//! Building the declaration graph from the oxc AST (`ts_bindings/collect.rs`).
//!
//! SWC's collector walks the IR; this one walks the oxc nodes the lowering
//! turns into those IR nodes. Identities are `(name, binder context)`, read
//! by span start from the binder's map. Two collection modes, as SWC's
//! namespace pass uses them:
//!
//! - `type_scopes` (SWC's `collect_for_namespace`): erased type syntax is
//!   walked, and names bound inside it (type parameters, signature
//!   parameters) record the namespace body owning their scope;
//! - otherwise (SWC's `collect_with_observer(LexicalScopeObserver)`): erased
//!   syntax is skipped, and scope owners come from the binder's walk
//!   (`TsBindings::with_lexical_scopes`).

use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use oxc_syntax::scope::ScopeFlags;
use rustc_hash::FxHashMap;

use super::*;
use crate::ctxt::Ctxt;

/// Collects the declaration graph of `program` with the binder's contexts
/// (`idents`, by span start). `type_scopes`: see the module docs.
pub(crate) fn collect(
  program: &Program<'_>,
  idents: &FxHashMap<u32, Ctxt>,
  type_scopes: bool,
) -> TsBindings {
  let mut collector = Collector {
    idents,
    type_owners: !type_scopes,
    type_scopes,
    bindings: TsBindings::default(),
    body: None,
    exported: false,
    ambient: false,
    is_module: false,
    implicit_exports: false,
    namespace_has_value: false,
    namespace_exports: Vec::new(),
    default_export: false,
  };
  collector.visit_program(program);
  for export in std::mem::take(&mut collector.namespace_exports) {
    collector.bindings.add_namespace_export(export);
  }
  let mut bindings = collector.bindings;
  bindings.resolve_aliases();
  bindings
}

struct Collector<'m> {
  idents: &'m FxHashMap<u32, Ctxt>,
  /// SWC's `TYPE_OWNERS`.
  type_owners: bool,
  /// SWC's `TsBindingObserver::TYPE_SCOPES`.
  type_scopes: bool,
  bindings: TsBindings,
  body: Option<TsNamespaceBodyId>,
  exported: bool,
  ambient: bool,
  is_module: bool,
  implicit_exports: bool,
  namespace_has_value: bool,
  namespace_exports: Vec<NamespaceExport>,
  /// The next function or class is the declaration of `export default`
  /// (an IR `FnExpr`/`ClassExpr`).
  default_export: bool,
}

/// Calls `op` with every binding identifier of a pattern (SWC's
/// `for_each_binding_ident`: no defaults, no computed keys, no types).
fn for_each_binding<'a>(pat: &BindingPattern<'a>, op: &mut impl FnMut(&BindingIdentifier<'a>)) {
  match pat {
    BindingPattern::BindingIdentifier(id) => op(id),
    BindingPattern::ObjectPattern(o) => {
      for prop in &o.properties {
        for_each_binding(&prop.value, op);
      }
      if let Some(rest) = &o.rest {
        for_each_binding(&rest.argument, op);
      }
    },
    BindingPattern::ArrayPattern(a) => {
      for el in a.elements.iter().flatten() {
        for_each_binding(el, op);
      }
      if let Some(rest) = &a.rest {
        for_each_binding(&rest.argument, op);
      }
    },
    BindingPattern::AssignmentPattern(a) => for_each_binding(&a.left, op),
  }
}

fn for_each_param<'a>(params: &FormalParameters<'a>, op: &mut impl FnMut(&BindingIdentifier<'a>)) {
  for item in &params.items {
    for_each_binding(&item.pattern, op);
  }
  if let Some(rest) = &params.rest {
    for_each_binding(&rest.rest.argument, op);
  }
}

/// `namespaces::item_has_value` for an oxc statement of a namespace body.
fn item_has_value(item: &Statement<'_>) -> bool {
  let declaration_has_value = |d: &Declaration<'_>| {
    !matches!(
      d,
      Declaration::TSInterfaceDeclaration(_)
        | Declaration::TSTypeAliasDeclaration(_)
        | Declaration::TSExternalModuleDeclaration(_)
        | Declaration::TSNamespaceDeclaration(_)
        | Declaration::TSGlobalDeclaration(_)
    )
  };
  match item {
    Statement::TSImportEqualsDeclaration(_) => false,
    Statement::ExportDeclaration(e) => match &e.declaration {
      Declaration::TSImportEqualsDeclaration(alias) => !alias.import_kind.is_type(),
      d => declaration_has_value(d),
    },
    Statement::ExportNamedDeclaration(e) => {
      !e.export_kind.is_type() && e.specifiers.iter().any(|s| !s.export_kind.is_type())
    },
    Statement::ExportFromDeclaration(e) => {
      !e.export_kind.is_type() && e.specifiers.iter().any(|s| !s.export_kind.is_type())
    },
    // `export * as ns from` is a named export with a namespace specifier.
    Statement::ExportAllDeclaration(e) if e.exported.is_some() => false,
    Statement::EmptyStatement(_) | Statement::TSNamespaceExportDeclaration(_) => false,
    _ if item.is_declaration() => declaration_has_value(item.to_declaration()),
    _ => true,
  }
}

fn export_name(name: &ModuleExportName<'_>) -> Option<(u32, String)> {
  match name {
    ModuleExportName::IdentifierName(i) => Some((i.span.start, i.name.to_string())),
    ModuleExportName::IdentifierReference(i) => Some((i.span.start, i.name.to_string())),
    ModuleExportName::StringLiteral(_) => None,
  }
}

fn string_value(s: &StringLiteral<'_>) -> String {
  match s.value.as_str() {
    Some(text) => text.to_owned(),
    None => String::from_utf8_lossy(s.value.as_bytes()).into_owned(),
  }
}

impl Collector<'_> {
  fn ctxt(&self, start: u32) -> Ctxt {
    self.idents.get(&start).copied().unwrap_or_default()
  }

  fn id(&self, ident: &BindingIdentifier<'_>) -> Id {
    (ident.name.to_string(), self.ctxt(ident.span.start))
  }

  fn record_owner(&mut self, id: Id) {
    let declaration = self.bindings.register(id, self.body);
    self.bindings.declarations[declaration.index()].value_space = true;
  }

  fn record_type_owner(&mut self, name: &str, start: u32) {
    let ctxt = self.ctxt(start);
    if self.type_owners || ctxt == Ctxt::UNRESOLVED {
      self.record_owner((name.to_owned(), ctxt));
    } else if let Some(body) = self.body {
      self.bindings.erased_scopes.insert(ctxt, body);
    }
  }

  fn record_params(&mut self, params: &FormalParameters<'_>) {
    let mut ids = Vec::new();
    for_each_param(params, &mut |id| {
      ids.push((id.name.to_string(), id.span.start))
    });
    for (name, start) in ids {
      let ctxt = self.ctxt(start);
      self.record_owner((name, ctxt));
    }
  }

  /// `visit_ts_fn_param` for a signature's parameters (and its `this`).
  fn record_type_params(
    &mut self,
    this: Option<&TSThisParameter<'_>>,
    params: &FormalParameters<'_>,
  ) {
    if let Some(this) = this {
      self.record_type_owner("this", this.this_span.start);
    }
    let mut ids = Vec::new();
    for_each_param(params, &mut |id| {
      ids.push((id.name.to_string(), id.span.start))
    });
    for (name, start) in ids {
      self.record_type_owner(&name, start);
    }
  }

  fn declaration(&mut self, id: Id, value: bool, ty: bool, exported: bool) -> TsDeclarationId {
    let declaration = self.bindings.register(id, self.body);
    let facts = &mut self.bindings.declarations[declaration.index()];
    facts.ambient = self.ambient && (!(facts.value_space || facts.type_space) || facts.ambient);
    facts.value_space |= value;
    facts.type_space |= ty;
    let Some(body) = self.body else {
      return declaration;
    };
    if !(exported || self.implicit_exports) {
      return declaration;
    }
    let owner = self.bindings.bodies[body.index()].container;
    let name = self.bindings.declaration(declaration).0.clone();
    let member = self.bindings.add_member(owner, name);
    if value {
      self.value_member(member, declaration);
    }
    let replace_erased = ty
      && self.bindings.members[member.index()]
        .erased
        .is_none_or(|previous| !self.bindings.declarations[previous.index()].type_space);
    if replace_erased {
      self.bindings.members[member.index()].erased = Some(declaration);
    }
    self.bindings.declarations[declaration.index()].member = Some(member);
    declaration
  }

  fn value_member(&mut self, member: TsMemberId, declaration: TsDeclarationId) {
    let previous = self.bindings.members[member.index()].value;
    let replaces_ambient = previous.is_some_and(|previous| {
      self.bindings.declarations[previous.index()].ambient && !self.ambient
    });
    if previous.is_none() || replaces_ambient {
      self.bindings.members[member.index()].value = Some(declaration);
    }
  }

  fn container(&mut self, declaration: TsDeclarationId) -> TsContainerId {
    let member = self.bindings.declarations[declaration.index()].member;
    let existing = member
      .and_then(|member| self.bindings.member(member).container)
      .or_else(|| self.bindings.declaration_container(declaration));
    let container = existing.unwrap_or_else(|| {
      let container = TsContainerId::from_index(self.bindings.containers.len());
      self.bindings.containers.push(Container { declaration });
      container
    });
    if let Some(member) = member {
      self.bindings.members[member.index()].container = Some(container);
    }
    self.bindings.declarations[declaration.index()].container = Some(container);
    container
  }

  fn type_candidate(&mut self, declaration: TsDeclarationId) {
    if let Some(member) = self.bindings.declarations[declaration.index()].member {
      self.bindings.members[member.index()]
        .erased
        .get_or_insert(declaration);
    }
  }

  fn namespace<'a>(&mut self, id: Id, body: &TSNamespaceDeclarationBody<'a>, declare: bool) {
    let exported = std::mem::take(&mut self.exported);
    let declaration = self.declaration(id, false, false, exported);
    let container = self.container(declaration);
    self.type_candidate(declaration);
    let next = TsNamespaceBodyId::from_index(self.bindings.bodies.len());
    self.bindings.bodies.push(NamespaceBody {
      container,
      parent: self.body,
    });
    self
      .bindings
      .bodies_by_start
      .insert(body.span().start, next);
    let previous_body = self.body.replace(next);
    let previous_ambient = self.ambient;
    self.ambient |= declare;
    let previous_implicit = self.implicit_exports;
    self.implicit_exports = self.ambient && !exports::has_export_specifiers(body);
    let previous_value = std::mem::take(&mut self.namespace_has_value);

    match body {
      TSNamespaceDeclarationBody::TSModuleBlock(block) => self.visit_ts_module_block(block),
      TSNamespaceDeclarationBody::TSNamespaceDeclaration(inner) => {
        // A dotted namespace segment is an implicitly exported namespace.
        self.exported = true;
        let id = self.id(&inner.id);
        self.namespace(id, &inner.body, inner.declare);
      },
    }

    let value = std::mem::replace(&mut self.namespace_has_value, previous_value);
    self.ambient = previous_ambient;
    self.implicit_exports = previous_implicit;
    self.body = previous_body;
    if value {
      self.bindings.declarations[declaration.index()].value_space = true;
      if let Some(member) = self.bindings.declarations[declaration.index()].member {
        self.value_member(member, declaration);
      }
      if self.body.is_some() {
        self.namespace_has_value = true;
      }
    }
  }

  /// `visit_module_item` for each item of a module or module block.
  fn module_items<'a>(&mut self, directives: &[Directive<'a>], body: &[Statement<'a>]) {
    for _ in directives {
      if self.body.is_some() && !self.namespace_has_value {
        self.namespace_has_value = true;
      }
    }
    for stmt in body {
      if self.body.is_some() && !self.namespace_has_value {
        self.namespace_has_value = item_has_value(stmt);
      }
      self.visit_statement(stmt);
    }
  }

  fn import_equals(&mut self, node: &TSImportEqualsDeclaration<'_>, is_export: bool) {
    let previous = std::mem::take(&mut self.implicit_exports);
    let type_only = node.import_kind.is_type();
    let id = self.id(&node.id);
    let declaration = self.declaration(id, !type_only, false, is_export);
    self.type_candidate(declaration);
    self.implicit_exports = previous;
    let path = match &node.module_reference {
      TSModuleReference::ExternalModuleReference(_) => None,
      TSModuleReference::IdentifierReference(root) => Some(AliasPath {
        root: (root.name.to_string(), self.ctxt(root.span.start)),
        members: Vec::new(),
      }),
      TSModuleReference::QualifiedName(q) => {
        let mut members = vec![q.right.name.to_string()];
        let mut left = &q.left;
        let root = loop {
          match left {
            TSTypeName::QualifiedName(inner) => {
              members.push(inner.right.name.to_string());
              left = &inner.left;
            },
            TSTypeName::IdentifierReference(root) => {
              break (root.name.to_string(), self.ctxt(root.span.start));
            },
            TSTypeName::ThisExpression(this) => {
              break ("this".to_owned(), self.ctxt(this.span.start));
            },
          }
        };
        members.reverse();
        Some(AliasPath { root, members })
      },
    };
    let alias = TsAliasId::from_index(self.bindings.aliases.len());
    self.bindings.aliases.push(TsAlias {
      declaration,
      is_type_only: type_only,
      path,
    });
    self.bindings.declarations[declaration.index()].alias = Some(alias);
    let _ = is_export;
  }

  fn erased<T>(&mut self, node: &T, walk: impl FnOnce(&mut Self, &T)) {
    if self.type_scopes {
      walk(self, node);
    }
  }
}

impl<'a> Visit<'a> for Collector<'_> {
  fn visit_program(&mut self, it: &Program<'a>) {
    self.is_module = it.body.iter().any(|item| match item {
      Statement::TSImportEqualsDeclaration(alias) => {
        matches!(
          alias.module_reference,
          TSModuleReference::ExternalModuleReference(_)
        )
      },
      Statement::TSNamespaceExportDeclaration(_) => false,
      _ => item.is_module_declaration(),
    });
    self.module_items(&it.directives, &it.body);
  }

  fn visit_ts_module_block(&mut self, it: &TSModuleBlock<'a>) {
    self.module_items(&it.directives, &it.body);
  }

  fn visit_ts_type(&mut self, it: &TSType<'a>) {
    self.erased(it, |s, it| walk::walk_ts_type(s, it));
  }

  fn visit_ts_class_implements(&mut self, it: &TSClassImplements<'a>) {
    self.erased(it, |s, it| walk::walk_ts_class_implements(s, it));
  }

  fn visit_ts_interface_heritage(&mut self, it: &TSInterfaceHeritage<'a>) {
    self.erased(it, |s, it| walk::walk_ts_interface_heritage(s, it));
  }

  fn visit_block_statement(&mut self, it: &BlockStatement<'a>) {
    let previous = std::mem::take(&mut self.implicit_exports);
    walk::walk_block_statement(self, it);
    self.implicit_exports = previous;
  }

  fn visit_static_block(&mut self, it: &StaticBlock<'a>) {
    let previous = std::mem::take(&mut self.implicit_exports);
    walk::walk_static_block(self, it);
    self.implicit_exports = previous;
  }

  fn visit_export_named_declaration(&mut self, it: &ExportNamedDeclaration<'a>) {
    let Some(body) = self.body else {
      return;
    };
    for specifier in &it.specifiers {
      let Some((start, source_name)) = export_name(&specifier.local) else {
        continue;
      };
      let name = if specifier.exported.span() == specifier.local.span() {
        source_name.clone()
      } else {
        match export_name(&specifier.exported) {
          Some((_, name)) => name,
          None => continue,
        }
      };
      let source = (source_name, self.ctxt(start));
      self.namespace_exports.push(NamespaceExport {
        body,
        source,
        name,
        type_only: it.export_kind.is_type() || specifier.export_kind.is_type(),
      });
    }
  }

  fn visit_export_from_declaration(&mut self, _: &ExportFromDeclaration<'a>) {}

  fn visit_export_all_declaration(&mut self, _: &ExportAllDeclaration<'a>) {}

  fn visit_export_declaration(&mut self, it: &ExportDeclaration<'a>) {
    if let Declaration::TSImportEqualsDeclaration(alias) = &it.declaration {
      self.import_equals(alias, true);
      return;
    }
    let previous = std::mem::replace(&mut self.exported, true);
    self.visit_declaration(&it.declaration);
    self.exported = previous;
  }

  fn visit_export_default_declaration(&mut self, it: &ExportDefaultDeclaration<'a>) {
    match &it.declaration {
      ExportDefaultDeclarationKind::FunctionDeclaration(_)
      | ExportDefaultDeclarationKind::ClassDeclaration(_) => {
        self.default_export = true;
        walk::walk_export_default_declaration(self, it);
        self.default_export = false;
      },
      _ => walk::walk_export_default_declaration(self, it),
    }
  }

  fn visit_function(&mut self, it: &Function<'a>, flags: ScopeFlags) {
    let default_export = std::mem::take(&mut self.default_export);
    match it.r#type {
      FunctionType::FunctionDeclaration | FunctionType::TSDeclareFunction if !default_export => {
        let exported = std::mem::take(&mut self.exported);
        if let Some(id) = &it.id {
          let id = self.id(id);
          self.declaration(id, true, false, exported);
        }
      },
      _ => {
        if let Some(id) = &it.id {
          let id = self.id(id);
          self.record_owner(id);
        }
      },
    }
    self.record_params(&it.params);
    walk::walk_function(self, it, flags);
  }

  fn visit_arrow_function_expression(&mut self, it: &ArrowFunctionExpression<'a>) {
    self.record_params(&it.params);
    walk::walk_arrow_function_expression(self, it);
  }

  fn visit_catch_clause(&mut self, it: &CatchClause<'a>) {
    if let Some(param) = &it.param {
      let mut ids = Vec::new();
      for_each_binding(&param.pattern, &mut |id| {
        ids.push((id.name.to_string(), id.span.start))
      });
      for (name, start) in ids {
        let ctxt = self.ctxt(start);
        self.record_owner((name, ctxt));
      }
    }
    walk::walk_catch_clause(self, it);
  }

  fn visit_ts_type_parameter(&mut self, it: &TSTypeParameter<'a>) {
    if self.type_scopes {
      self.record_type_owner(it.name.name.as_str(), it.name.span.start);
      if let Some(c) = &it.constraint {
        self.visit_ts_type(c);
      }
      if let Some(d) = &it.default {
        self.visit_ts_type(d);
      }
    }
  }

  fn visit_ts_mapped_type(&mut self, it: &TSMappedType<'a>) {
    // The IR's mapped type parameter (`visit_ts_type_param`).
    self.record_type_owner(it.key.name.as_str(), it.key.span.start);
    self.visit_ts_type(&it.constraint);
    if let Some(name_type) = &it.name_type {
      self.visit_ts_type(name_type);
    }
    if let Some(ty) = &it.type_annotation {
      self.visit_ts_type(ty);
    }
  }

  fn visit_ts_function_type(&mut self, it: &TSFunctionType<'a>) {
    self.record_type_params(it.this_param.as_deref(), &it.params);
    walk::walk_ts_function_type(self, it);
  }

  fn visit_ts_constructor_type(&mut self, it: &TSConstructorType<'a>) {
    self.record_type_params(None, &it.params);
    walk::walk_ts_constructor_type(self, it);
  }

  fn visit_ts_call_signature_declaration(&mut self, it: &TSCallSignatureDeclaration<'a>) {
    self.record_type_params(it.this_param.as_deref(), &it.params);
    walk::walk_ts_call_signature_declaration(self, it);
  }

  fn visit_ts_construct_signature_declaration(&mut self, it: &TSConstructSignatureDeclaration<'a>) {
    self.record_type_params(None, &it.params);
    walk::walk_ts_construct_signature_declaration(self, it);
  }

  fn visit_ts_method_signature(&mut self, it: &TSMethodSignature<'a>) {
    if it.kind != TSMethodSignatureKind::Get {
      self.record_type_params(it.this_param.as_deref(), &it.params);
    }
    walk::walk_ts_method_signature(self, it);
  }

  fn visit_ts_index_signature(&mut self, it: &TSIndexSignature<'a>) {
    if self.type_scopes {
      self.record_type_owner(it.parameter.name.as_str(), it.parameter.span.start);
      walk::walk_ts_index_signature(self, it);
    }
  }

  fn visit_class(&mut self, it: &Class<'a>) {
    let default_export = std::mem::take(&mut self.default_export);
    if let Some(id) = &it.id {
      let id = self.id(id);
      if it.r#type == ClassType::ClassDeclaration && !default_export {
        let exported = std::mem::take(&mut self.exported);
        self.declaration(id, true, true, exported);
      } else {
        self.record_owner(id);
      }
    }
    walk::walk_class(self, it);
  }

  fn visit_variable_declaration(&mut self, it: &VariableDeclaration<'a>) {
    let exported = std::mem::take(&mut self.exported);
    let mut ids = Vec::new();
    for declarator in &it.declarations {
      for_each_binding(&declarator.id, &mut |id| {
        ids.push((id.name.to_string(), id.span.start))
      });
    }
    for (name, start) in ids {
      let ctxt = self.ctxt(start);
      self.declaration((name, ctxt), true, false, exported);
    }
    walk::walk_variable_declaration(self, it);
  }

  fn visit_ts_interface_declaration(&mut self, it: &TSInterfaceDeclaration<'a>) {
    let exported = std::mem::take(&mut self.exported);
    let id = self.id(&it.id);
    self.declaration(id, false, true, exported);
    self.erased(it, |s, it| walk::walk_ts_interface_declaration(s, it));
  }

  fn visit_ts_type_alias_declaration(&mut self, it: &TSTypeAliasDeclaration<'a>) {
    let exported = std::mem::take(&mut self.exported);
    let id = self.id(&it.id);
    self.declaration(id, false, true, exported);
    self.erased(it, |s, it| walk::walk_ts_type_alias_declaration(s, it));
  }

  fn visit_ts_enum_declaration(&mut self, it: &TSEnumDeclaration<'a>) {
    let exported = std::mem::take(&mut self.exported);
    let id = self.id(&it.id);
    let declaration = self.declaration(id, true, true, exported);
    let owner = self.container(declaration);
    for member in &it.body.members {
      let name = match &member.id {
        TSEnumMemberName::Identifier(id) => id.name.to_string(),
        TSEnumMemberName::String(s) | TSEnumMemberName::ComputedString(s) => string_value(s),
        TSEnumMemberName::ComputedTemplateString(_) => continue,
      };
      let member = self.bindings.add_member(owner, name);
      self.bindings.members[member.index()].kind = MemberKind::Enum;
    }
    for member in &it.body.members {
      if let Some(init) = &member.initializer {
        self.visit_expression(init);
      }
    }
  }

  fn visit_ts_namespace_declaration(&mut self, it: &TSNamespaceDeclaration<'a>) {
    let id = self.id(&it.id);
    self.namespace(id, &it.body, it.declare);
  }

  fn visit_ts_external_module_declaration(&mut self, it: &TSExternalModuleDeclaration<'a>) {
    self.exported = false;
    let previous = std::mem::replace(&mut self.ambient, true);
    if let Some(body) = &it.body {
      self.visit_ts_module_block(body);
    }
    self.ambient = previous;
  }

  fn visit_ts_global_declaration(&mut self, it: &TSGlobalDeclaration<'a>) {
    self.exported = false;
    let previous = std::mem::replace(&mut self.ambient, true);
    self.visit_ts_module_block(&it.body);
    self.ambient = previous;
  }

  fn visit_import_declaration(&mut self, it: &ImportDeclaration<'a>) {
    for specifier in it.specifiers.iter().flatten() {
      let local = specifier.local();
      let id = self.id(local);
      self.record_owner(id);
    }
  }

  fn visit_ts_import_equals_declaration(&mut self, it: &TSImportEqualsDeclaration<'a>) {
    self.import_equals(it, false);
  }
}

use oxc_span::GetSpan;
