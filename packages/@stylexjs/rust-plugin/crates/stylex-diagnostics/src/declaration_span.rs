//! Finds where a name is declared in the module a code frame reads from.
//!
//! Like `@stylexjs/babel-plugin`, which frames `binding.path`, refusals point at the declaration.
//! The lookup goes by name because the compiler's spans index a different source.

use stylex_oxc_ast::{
  Atom, DUMMY_SP,
  ast::*,
  span::Span,
  syntax::scope::ScopeFlags,
  visit::{Visit, walk},
};

/// The span of `name`'s declaration in `module`, or [`DUMMY_SP`] if nothing declares it.
/// A module-level declaration wins over a nested one; otherwise the first in source order wins.
pub fn find_declaration_span(module: &Program<'_>, name: &Atom) -> Span {
  if let Some(span) = module_level_declaration(module, name) {
    return span;
  }

  let mut finder = DeclarationFinder { name, found: None };

  finder.visit_program(module);

  finder.found.unwrap_or(DUMMY_SP)
}

/// The declaration of `name` among the module's top-level statements.
fn module_level_declaration(module: &Program<'_>, name: &Atom) -> Option<Span> {
  module.body.iter().find_map(|statement| match statement {
    Statement::ExportDeclaration(export) => declared_by(&export.declaration, name),
    Statement::ImportDeclaration(import) => import
      .specifiers
      .iter()
      .flatten()
      .find_map(|specifier| import_specifier_declaring(specifier, name)),
    // `export default function f() {}` binds `f` as well as exporting it.
    Statement::ExportDefaultDeclaration(export) => match &export.declaration {
      ExportDefaultDeclarationKind::FunctionDeclaration(function) => {
        named_span(function.id.as_ref(), function.span, name)
      },
      ExportDefaultDeclarationKind::ClassDeclaration(class) => {
        named_span(class.id.as_ref(), class.span, name)
      },
      _ => None,
    },
    statement => statement
      .as_declaration()
      .and_then(|declaration| declared_by(declaration, name)),
  })
}

/// The span within `declaration` that binds `name`, if it binds it at all.
fn declared_by(declaration: &Declaration<'_>, name: &Atom) -> Option<Span> {
  match declaration {
    // `using` bindings are left to the visitor, as SWC kept them apart from `var`.
    Declaration::VariableDeclaration(variable) if !variable.kind.is_using() => variable
      .declarations
      .iter()
      .find(|declarator| binds_name(&declarator.id, name))
      .map(|declarator| declarator.span),
    Declaration::FunctionDeclaration(function) => {
      named_span(function.id.as_ref(), function.span, name)
    },
    Declaration::ClassDeclaration(class) => named_span(class.id.as_ref(), class.span, name),
    // Enums and value namespaces bind values once stripped; `declare` forms bind nothing.
    Declaration::TSEnumDeclaration(enumeration) => {
      (!enumeration.declare && enumeration.id.name == name.as_str()).then_some(enumeration.span)
    },
    Declaration::TSNamespaceDeclaration(module)
      if !module.declare
        && module.kind == TSNamespaceDeclarationKind::Namespace
        && module.id.name == name.as_str() =>
    {
      Some(module.span)
    },
    // Type aliases and interfaces bind no value; the visitor finds `using` bindings.
    _ => None,
  }
}

/// The import specifier that binds `name` locally, which is what upstream's `binding.path` is.
fn import_specifier_declaring(
  specifier: &ImportDeclarationSpecifier<'_>,
  name: &Atom,
) -> Option<Span> {
  let (local, span) = match specifier {
    ImportDeclarationSpecifier::ImportSpecifier(named) => (&named.local, named.span),
    ImportDeclarationSpecifier::ImportDefaultSpecifier(default) => (&default.local, default.span),
    ImportDeclarationSpecifier::ImportNamespaceSpecifier(namespace) => {
      (&namespace.local, namespace.span)
    },
  };

  (local.name == name.as_str()).then_some(span)
}

/// `span`, if `ident` is `name`.
fn named_span(ident: Option<&BindingIdentifier<'_>>, span: Span, name: &Atom) -> Option<Span> {
  ident
    .filter(|ident| ident.name == name.as_str())
    .map(|_| span)
}

/// A visitor that records the first declaration of `name` it reaches.
///
/// It does not enter types, as SWC's `noop_visit_type!` did not. Names SWC held as a plain
/// `Ident` and oxc holds as a `BindingIdentifier` (an enum's or a namespace's name, a type
/// parameter, an `import x =` alias) are skipped, so they still bind nothing here.
struct DeclarationFinder<'n> {
  name: &'n Atom,
  found: Option<Span>,
}

impl DeclarationFinder<'_> {
  fn done(&self) -> bool {
    self.found.is_some()
  }

  /// Records `span` as the declaration; callers check [`Self::done`] first.
  fn record(&mut self, span: Span) {
    self.found = Some(span);
  }

  /// Whether `ident` is the name being looked for.
  fn names_it(&self, ident: &BindingIdentifier<'_>) -> bool {
    ident.name == self.name.as_str()
  }
}

impl<'a> Visit<'a> for DeclarationFinder<'_> {
  /// Frames the whole declarator (`c = 'red'`), including names bound by destructuring.
  fn visit_variable_declarator(&mut self, declarator: &VariableDeclarator<'a>) {
    if self.done() {
      return;
    }

    if binds_name(&declarator.id, self.name) {
      self.record(declarator.span);
      return;
    }

    walk::walk_variable_declarator(self, declarator);
  }

  /// A named `function`, declared or as an expression, underlined whole, as upstream's frame
  /// is. A function expression binds its name inside its own scope.
  fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
    if self.done() {
      return;
    }

    if function
      .id
      .as_ref()
      .is_some_and(|ident| self.names_it(ident))
    {
      self.record(function.span);
      return;
    }

    // As SWC's visitor did: the parameters and the body, not the name or the types.
    let _ = flags;
    self.visit_formal_parameters(&function.params);
    if let Some(body) = &function.body {
      self.visit_function_body(body);
    }
  }

  /// A named `class`, declared or as an expression, underlined whole, as upstream's frame is.
  fn visit_class(&mut self, class: &Class<'a>) {
    if self.done() {
      return;
    }

    if class.id.as_ref().is_some_and(|ident| self.names_it(ident)) {
      self.record(class.span);
      return;
    }

    // In SWC's field order: decorators, body, then the superclass.
    for decorator in &class.decorators {
      self.visit_decorator(decorator);
    }
    self.visit_class_body(&class.body);
    if let Some(heritage) = &class.heritage {
      self.visit_expression(&heritage.expression);
    }
  }

  /// Any other binding position, such as a parameter or a `catch` binding.
  fn visit_binding_identifier(&mut self, ident: &BindingIdentifier<'a>) {
    if !self.done() && self.names_it(ident) {
      self.record(ident.span);
    }
  }

  /// SWC parsed an arrow's parameters as expressions first, so a parameter's binding
  /// identifier spanned its type annotation (`c: string`). Function and `catch` parameters
  /// kept the name's own span.
  fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
    if self.done() {
      return;
    }

    for param in &arrow.params.items {
      if let BindingPattern::BindingIdentifier(ident) = &param.pattern
        && self.names_it(ident)
      {
        self.record(annotated_span(ident, param.type_annotation.as_deref()));
        return;
      }
      self.visit_formal_parameter(param);
      if self.done() {
        return;
      }
    }
    if let Some(rest) = &arrow.params.rest {
      self.visit_formal_parameter_rest(rest);
    }
    self.visit_arrow_function_body(&arrow.body);
  }

  fn visit_ts_enum_declaration(&mut self, enumeration: &TSEnumDeclaration<'a>) {
    self.visit_ts_enum_body(&enumeration.body);
  }

  fn visit_ts_namespace_declaration(&mut self, module: &TSNamespaceDeclaration<'a>) {
    self.visit_ts_namespace_declaration_body(&module.body);
  }

  fn visit_ts_import_equals_declaration(&mut self, _: &TSImportEqualsDeclaration<'a>) {}

  // What `noop_visit_type!` skipped.
  fn visit_ts_type(&mut self, _: &TSType<'a>) {}
  fn visit_ts_type_annotation(&mut self, _: &TSTypeAnnotation<'a>) {}
  fn visit_ts_type_parameter_declaration(&mut self, _: &TSTypeParameterDeclaration<'a>) {}
  fn visit_ts_type_parameter_instantiation(&mut self, _: &TSTypeParameterInstantiation<'a>) {}
  fn visit_ts_type_alias_declaration(&mut self, _: &TSTypeAliasDeclaration<'a>) {}
  fn visit_ts_interface_declaration(&mut self, _: &TSInterfaceDeclaration<'a>) {}
  fn visit_ts_index_signature(&mut self, _: &TSIndexSignature<'a>) {}
  fn visit_ts_class_implements(&mut self, _: &TSClassImplements<'a>) {}
}

/// The span of `ident` through the end of its type annotation, if it has one.
fn annotated_span(
  ident: &BindingIdentifier<'_>,
  annotation: Option<&TSTypeAnnotation<'_>>,
) -> Span {
  match annotation {
    Some(annotation) => Span::new(ident.span.start, annotation.span.end),
    None => ident.span,
  }
}

/// Whether `pattern` binds `name`, directly or through destructuring.
fn binds_name(pattern: &BindingPattern<'_>, name: &Atom) -> bool {
  match pattern {
    BindingPattern::BindingIdentifier(ident) => ident.name == name.as_str(),
    BindingPattern::ArrayPattern(array) => {
      array
        .elements
        .iter()
        .flatten()
        .any(|element| binds_name(element, name))
        || array
          .rest
          .as_ref()
          .is_some_and(|rest| binds_name(&rest.argument, name))
    },
    BindingPattern::ObjectPattern(object) => {
      object
        .properties
        .iter()
        .any(|property| binds_name(&property.value, name))
        || object
          .rest
          .as_ref()
          .is_some_and(|rest| binds_name(&rest.argument, name))
    },
    BindingPattern::AssignmentPattern(assign) => binds_name(&assign.left, name),
  }
}

#[cfg(test)]
#[path = "tests/declaration_span_test.rs"]
mod tests;
