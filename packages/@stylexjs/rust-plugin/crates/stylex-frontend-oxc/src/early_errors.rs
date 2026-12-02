//! Early errors SWC's parser reports and oxc's parser leaves to its semantic
//! pass, which the front end does not run.
//!
//! One walk over the AST, before binding and lowering, applies the rules as
//! SWC 47 applies them, including where SWC differs from the specification.
//! The walk also carries the stack bound of `limits::Depth`.
//!
//!
//! - `break` and `continue`: a `break` is allowed in loops, `switch` and
//!   labeled statements, a `continue` in loops; a labeled jump needs a label
//!   of an enclosing statement, and labels may not repeat. Function bodies
//!   (arrows included) start afresh; class static blocks do not.
//! - Strict mode (modules, class bodies, and code after a leading
//!   `"use strict"` directive): no `with`, no labeled function declarations,
//!   no legacy octal literals or escapes, no `eval` or `arguments` bindings or
//!   assignment targets, no strict reserved words as identifiers. A
//!   function's own directive does not cover its name or parameters.
//! - In modules, `await` is never an identifier.
//! - Everywhere: `let` is not a lexical binding name; function declarations
//!   are not statement bodies; for-in/of heads take no initializer (sloppy
//!   `var … in` aside); one constructor per class; no duplicate private names
//!   (a getter and a setter pair aside) and no `delete` of a private field;
//!   no `"use strict"` in a function with non-simple parameters; no `yield` in
//!   generator or arrow parameters and no `await` in async parameters.
//! - JavaScript (not TypeScript): `super.x` only in methods, accessors, class
//!   bodies and arrows within them; for Flow input, `super()` only within a
//!   constructor.
//! - TypeScript: abstract members only in abstract classes.

use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use oxc_span::{GetSpan, Span};
use oxc_syntax::scope::ScopeFlags;

use crate::Dialect;
use crate::limits::Depth;

/// Words that are not identifiers in strict mode.
fn strict_reserved(name: &str) -> bool {
  matches!(
    name,
    "implements"
      | "interface"
      | "package"
      | "private"
      | "protected"
      | "public"
      | "static"
      | "let"
      | "yield"
  )
}

const EVAL_OR_ARGUMENTS: &str =
  "'eval' and 'arguments' cannot be used as a binding identifier in strict mode";
const INVALID_LHS: &str =
  "The left-hand side of an assignment expression must be a variable or a property access.";
const AWAIT_IDENT: &str = "`await` cannot be used as an identifier in an async context";
const LET_LEXICAL: &str =
  "Unexpected token `let`. Expected let is reserved in const, let, class declaration";
const DECL_NOT_ALLOWED: &str = "Declaration is not allowed";
const FOR_INITIALIZER: &str = "Unexpected initializer in for in/of loop";
const ILLEGAL_USE_STRICT: &str =
  "Illegal 'use strict' directive in function with non-simple parameter list.";

/// The context that nested functions, classes and statements change.
#[derive(Clone, Default)]
struct State<'a> {
  strict: bool,
  labels: Vec<&'a str>,
  break_allowed: bool,
  continue_allowed: bool,
  /// `super.x` is allowed (JavaScript only).
  super_property: bool,
  /// `super()` is allowed (Flow only).
  super_call: bool,
  /// In the parameters of a generator or an arrow: `yield` is an error.
  yield_banned: bool,
  /// In the parameters of an async function: `await` is an error.
  await_banned: bool,
  /// In the names of a `let`, `const` or class declaration.
  lexical: bool,
}

pub(crate) struct EarlyErrors<'a, 's> {
  source: &'s str,
  module: bool,
  typescript: bool,
  flow: bool,
  state: State<'a>,
  /// What the next `visit_function` belongs to.
  next_function: FunctionRole,
  /// The stack bound of this walk, which also bounds binding and lowering.
  pub depth: Depth,
  pub error: Option<(String, Span)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FunctionRole {
  Plain,
  Method,
  Constructor,
}

fn is_use_strict(directive: &Directive<'_>) -> bool {
  directive.directive == "use strict"
}

/// SWC's message for a legacy octal or decimal number in strict mode.
fn legacy_number(raw: &str) -> Option<&'static str> {
  let bytes = raw.as_bytes();
  if bytes.len() > 1 && bytes[0] == b'0' && bytes[1].is_ascii_digit() {
    let decimal = raw.contains(['8', '9']) && !raw.contains('.');
    Some(if decimal {
      "Legacy decimal escape is not permitted in strict mode"
    } else {
      "Legacy octal escape is not permitted in strict mode"
    })
  } else {
    None
  }
}

/// Whether a string literal's raw text has a legacy octal escape (`\1`-`\7`,
/// or `\0` before an octal digit).
fn has_legacy_escape(raw: &str) -> bool {
  if !raw.contains('\\') {
    return false;
  }
  let bytes = raw.as_bytes();
  let mut i = 0;
  while i + 1 < bytes.len() {
    if bytes[i] == b'\\' {
      match bytes[i + 1] {
        b'1'..=b'7' => return true,
        b'0' if bytes.get(i + 2).is_some_and(|c| (b'0'..=b'7').contains(c)) => return true,
        _ => {},
      }
      i += 2;
    } else {
      i += 1;
    }
  }
  false
}

impl<'a, 's> EarlyErrors<'a, 's> {
  pub(crate) fn new(source: &'s str, dialect: Dialect, module: bool) -> Self {
    EarlyErrors {
      source,
      module,
      typescript: matches!(dialect, Dialect::TypeScript | Dialect::Tsx),
      flow: dialect == Dialect::Flow,
      state: State {
        strict: module,
        ..State::default()
      },
      next_function: FunctionRole::Plain,
      depth: Depth::new(),
      error: None,
    }
  }

  fn report(&mut self, message: impl Into<String>, span: Span) {
    if self.error.is_none() {
      self.error = Some((message.into(), span));
    }
  }

  /// Runs `f` with the state `update` gives, then restores the state.
  fn with(&mut self, update: impl FnOnce(&mut State<'a>), f: impl FnOnce(&mut Self)) {
    let saved = self.state.clone();
    update(&mut self.state);
    f(self);
    self.state = saved;
  }

  fn check_identifier(&mut self, name: &str, span: Span) {
    if self.module && name == "await" {
      self.report(AWAIT_IDENT, span);
    } else if self.state.strict && strict_reserved(name) {
      self.report(
        format!("`{name}` cannot be used as an identifier in strict mode"),
        span,
      );
    }
  }

  fn check_binding(&mut self, name: &str, span: Span) {
    if self.state.lexical && name == "let" {
      self.report(LET_LEXICAL, span);
    } else if self.state.strict && matches!(name, "eval" | "arguments") {
      self.report(EVAL_OR_ARGUMENTS, span);
    } else {
      self.check_identifier(name, span);
    }
  }

  fn check_statement_body(&mut self, body: &Statement<'a>) {
    if let Statement::FunctionDeclaration(function) = body {
      self.report(DECL_NOT_ALLOWED, function.span);
    }
  }

  /// A function body's directives: strictness for the body, and the
  /// non-simple parameter rule.
  fn body_strict(&mut self, params: &FormalParameters<'a>, directives: &[Directive<'a>]) -> bool {
    let simple = params.rest.is_none()
      && params.items.iter().all(|param| {
        param.initializer.is_none() && matches!(param.pattern, BindingPattern::BindingIdentifier(_))
      });
    if !simple {
      if let Some(directive) = directives.iter().find(|d| is_use_strict(d)) {
        self.report(ILLEGAL_USE_STRICT, directive.span);
      }
    }
    directives.first().is_some_and(is_use_strict)
  }

  fn for_in_of_head(&mut self, left: &ForStatementLeft<'a>, of: bool) {
    let ForStatementLeft::VariableDeclaration(declaration) = left else {
      return;
    };
    let Some(init) = declaration
      .declarations
      .first()
      .and_then(|d| d.init.as_ref())
    else {
      return;
    };
    let sloppy_var_in =
      !of && !self.state.strict && declaration.kind == VariableDeclarationKind::Var;
    if !sloppy_var_in {
      self.report(FOR_INITIALIZER, init.span());
    }
  }

  fn check_class_body(&mut self, class: &Class<'a>) {
    let mut constructors = 0;
    let mut private: Vec<(&str, Option<MethodDefinitionKind>, Span)> = Vec::new();
    for element in &class.body.body {
      let (key, kind, abstract_member) = match element {
        ClassElement::MethodDefinition(method) => {
          if method.kind == MethodDefinitionKind::Constructor && method.value.body.is_some() {
            constructors += 1;
            if constructors > 1 {
              self.report("A class can only have one constructor", method.span);
            }
          }
          (
            &method.key,
            Some(method.kind),
            method.r#type == MethodDefinitionType::TSAbstractMethodDefinition,
          )
        },
        ClassElement::PropertyDefinition(property) => (
          &property.key,
          None,
          property.r#type == PropertyDefinitionType::TSAbstractPropertyDefinition,
        ),
        ClassElement::AccessorProperty(accessor) => (
          &accessor.key,
          None,
          accessor.r#type == AccessorPropertyType::TSAbstractAccessorProperty,
        ),
        _ => continue,
      };
      if abstract_member && !class.r#abstract {
        self.report(
          "Abstract methods can only appear within an abstract class.",
          element.span(),
        );
      }
      if let PropertyKey::PrivateIdentifier(name) = key {
        let accessor =
          kind.filter(|k| matches!(k, MethodDefinitionKind::Get | MethodDefinitionKind::Set));
        let clash = private.iter().any(|(other, other_kind, _)| {
          *other == name.name.as_str()
            && !(accessor.is_some()
              && other_kind.is_some()
              && accessor != *other_kind
              && matches!(
                other_kind,
                Some(MethodDefinitionKind::Get | MethodDefinitionKind::Set)
              ))
        });
        if clash {
          self.report("Expected an identifier", name.span);
        }
        private.push((name.name.as_str(), kind, name.span));
      }
    }
  }
}

/// Counts a node toward the walk's depth bound, and stops descending past
/// it.
macro_rules! nest {
  ($self:ident, $it:ident, $statements:expr, $expressions:expr, $walk:path) => {{
    if $self.depth.enter($it.span(), $statements, $expressions) {
      $walk($self, $it);
      $self.depth.leave($statements, $expressions);
    }
  }};
}

impl<'a> Visit<'a> for EarlyErrors<'a, '_> {
  // The depth bound.

  fn visit_statement(&mut self, it: &Statement<'a>) {
    nest!(self, it, 1, 0, walk::walk_statement)
  }

  fn visit_function_body(&mut self, it: &FunctionBody<'a>) {
    nest!(self, it, 1, 0, walk::walk_function_body)
  }

  fn visit_class_body(&mut self, it: &ClassBody<'a>) {
    nest!(self, it, 1, 0, walk::walk_class_body)
  }

  fn visit_ts_module_block(&mut self, it: &TSModuleBlock<'a>) {
    nest!(self, it, 1, 0, walk::walk_ts_module_block)
  }

  fn visit_ts_namespace_declaration(&mut self, it: &TSNamespaceDeclaration<'a>) {
    nest!(self, it, 1, 0, walk::walk_ts_namespace_declaration)
  }

  fn visit_expression(&mut self, it: &Expression<'a>) {
    nest!(self, it, 0, 1, walk::walk_expression)
  }

  fn visit_ts_type(&mut self, it: &TSType<'a>) {
    nest!(self, it, 0, 1, walk::walk_ts_type)
  }

  fn visit_binding_pattern(&mut self, it: &BindingPattern<'a>) {
    nest!(self, it, 0, 1, walk::walk_binding_pattern)
  }

  fn visit_assignment_target(&mut self, it: &AssignmentTarget<'a>) {
    nest!(self, it, 0, 1, walk::walk_assignment_target)
  }

  fn visit_jsx_element(&mut self, it: &JSXElement<'a>) {
    nest!(self, it, 0, 1, walk::walk_jsx_element)
  }

  fn visit_jsx_fragment(&mut self, it: &JSXFragment<'a>) {
    nest!(self, it, 0, 1, walk::walk_jsx_fragment)
  }

  fn visit_jsx_member_expression(&mut self, it: &JSXMemberExpression<'a>) {
    nest!(self, it, 0, 1, walk::walk_jsx_member_expression)
  }

  fn visit_ts_import_type_qualifier(&mut self, it: &TSImportTypeQualifier<'a>) {
    nest!(self, it, 0, 1, walk::walk_ts_import_type_qualifier)
  }

  fn visit_program(&mut self, it: &Program<'a>) {
    if !self.module && it.directives.first().is_some_and(is_use_strict) {
      self.state.strict = true;
    }
    walk::walk_program(self, it);
  }

  // Identifiers.

  fn visit_binding_identifier(&mut self, it: &BindingIdentifier<'a>) {
    self.check_binding(it.name.as_str(), it.span);
  }

  fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
    self.check_identifier(it.name.as_str(), it.span);
  }

  fn visit_import_specifier(&mut self, _it: &ImportSpecifier<'a>) {
    // SWC checks no names here.
  }

  // Type names count toward the depth bound but are not checked.
  fn visit_ts_type_name(&mut self, it: &TSTypeName<'a>) {
    if self.depth.enter(it.span(), 0, 1) {
      if let TSTypeName::QualifiedName(name) = it {
        self.visit_ts_type_name(&name.left);
      }
      self.depth.leave(0, 1);
    }
  }

  fn visit_simple_assignment_target(&mut self, it: &SimpleAssignmentTarget<'a>) {
    if let SimpleAssignmentTarget::AssignmentTargetIdentifier(id) = it {
      if self.state.strict && matches!(id.name.as_str(), "eval" | "arguments") {
        self.report(INVALID_LHS, id.span);
      }
    }
    walk::walk_simple_assignment_target(self, it);
  }

  fn visit_assignment_target_property_identifier(
    &mut self,
    it: &AssignmentTargetPropertyIdentifier<'a>,
  ) {
    if self.state.strict && matches!(it.binding.name.as_str(), "eval" | "arguments") {
      self.report(EVAL_OR_ARGUMENTS, it.binding.span);
    }
    walk::walk_assignment_target_property_identifier(self, it);
  }

  fn visit_variable_declaration(&mut self, it: &VariableDeclaration<'a>) {
    let lexical = !matches!(it.kind, VariableDeclarationKind::Var);
    for declarator in &it.declarations {
      self.with(
        |s| s.lexical = lexical,
        |v| v.visit_binding_pattern(&declarator.id),
      );
      if let Some(type_annotation) = &declarator.type_annotation {
        self.visit_ts_type_annotation(type_annotation);
      }
      if let Some(init) = &declarator.init {
        self.visit_expression(init);
      }
    }
  }

  // Literals.

  fn visit_numeric_literal(&mut self, it: &NumericLiteral<'a>) {
    if self.state.strict {
      let raw = it.raw.map_or_else(
        || &self.source[it.span.start as usize..it.span.end as usize],
        |raw| raw.as_str(),
      );
      if let Some(message) = legacy_number(raw) {
        self.report(message, it.span);
      }
    }
  }

  fn visit_string_literal(&mut self, it: &StringLiteral<'a>) {
    if self.state.strict {
      let raw = it.raw.map_or_else(
        || &self.source[it.span.start as usize..it.span.end as usize],
        |raw| raw.as_str(),
      );
      if has_legacy_escape(raw) {
        self.report(
          "Legacy octal escape is not permitted in strict mode",
          it.span,
        );
      }
    }
  }

  fn visit_jsx_attribute_value(&mut self, it: &JSXAttributeValue<'a>) {
    // JSX attribute strings have no escapes.
    if !matches!(it, JSXAttributeValue::StringLiteral(_)) {
      walk::walk_jsx_attribute_value(self, it);
    }
  }

  fn visit_directive(&mut self, it: &Directive<'a>) {
    self.visit_string_literal(&it.expression);
  }

  // Statements.

  fn visit_labeled_statement(&mut self, it: &LabeledStatement<'a>) {
    let name = it.label.name.as_str();
    self.check_identifier(name, it.label.span);
    if self.state.labels.contains(&name) {
      self.report(format!("Label {name} is already declared"), it.label.span);
    }
    if let Statement::FunctionDeclaration(function) = &it.body {
      if self.state.strict {
        self.report("Function cannot be labelled in strict mode", function.span);
      }
    }
    self.with(
      |s| {
        s.labels.push(name);
        s.break_allowed = true;
      },
      |v| v.visit_statement(&it.body),
    );
  }

  fn visit_break_statement(&mut self, it: &BreakStatement<'a>) {
    match &it.label {
      Some(label) if !self.state.labels.contains(&label.name.as_str()) => self.report(
        "A 'break' statement can only jump to a label of an enclosing statement",
        it.span,
      ),
      None if !self.state.break_allowed => self.report(
        "A 'break' statement can only be used within an enclosing iteration or switch statement",
        it.span,
      ),
      _ => {},
    }
  }

  fn visit_continue_statement(&mut self, it: &ContinueStatement<'a>) {
    if !self.state.continue_allowed {
      self.report(
        "A 'continue' statement can only jump to a label of an enclosing iteration statement",
        it.span,
      );
    } else if let Some(label) = &it.label {
      if !self.state.labels.contains(&label.name.as_str()) {
        self.report("Jump target cannot cross function boundary", it.span);
      }
    }
  }

  fn visit_with_statement(&mut self, it: &WithStatement<'a>) {
    if self.state.strict {
      self.report("With statement are not allowed in strict mode", it.span);
    }
    walk::walk_with_statement(self, it);
  }

  fn visit_if_statement(&mut self, it: &IfStatement<'a>) {
    self.check_statement_body(&it.consequent);
    if let Some(alternate) = &it.alternate {
      self.check_statement_body(alternate);
    }
    walk::walk_if_statement(self, it);
  }

  fn visit_switch_statement(&mut self, it: &SwitchStatement<'a>) {
    self.visit_expression(&it.discriminant);
    self.with(
      |s| s.break_allowed = true,
      |v| v.visit_switch_cases(&it.cases),
    );
  }

  fn visit_while_statement(&mut self, it: &WhileStatement<'a>) {
    self.visit_expression(&it.test);
    self.check_statement_body(&it.body);
    self.with(
      |s| {
        s.break_allowed = true;
        s.continue_allowed = true;
      },
      |v| v.visit_statement(&it.body),
    );
  }

  fn visit_do_while_statement(&mut self, it: &DoWhileStatement<'a>) {
    self.check_statement_body(&it.body);
    self.with(
      |s| {
        s.break_allowed = true;
        s.continue_allowed = true;
      },
      |v| v.visit_statement(&it.body),
    );
    self.visit_expression(&it.test);
  }

  fn visit_for_statement(&mut self, it: &ForStatement<'a>) {
    if let Some(init) = &it.init {
      self.visit_for_statement_init(init);
    }
    if let Some(test) = &it.test {
      self.visit_expression(test);
    }
    if let Some(update) = &it.update {
      self.visit_expression(update);
    }
    self.check_statement_body(&it.body);
    self.with(
      |s| {
        s.break_allowed = true;
        s.continue_allowed = true;
      },
      |v| v.visit_statement(&it.body),
    );
  }

  fn visit_for_in_statement(&mut self, it: &ForInStatement<'a>) {
    self.for_in_of_head(&it.left, false);
    self.visit_for_statement_left(&it.left);
    self.visit_expression(&it.right);
    self.check_statement_body(&it.body);
    self.with(
      |s| {
        s.break_allowed = true;
        s.continue_allowed = true;
      },
      |v| v.visit_statement(&it.body),
    );
  }

  fn visit_for_of_statement(&mut self, it: &ForOfStatement<'a>) {
    self.for_in_of_head(&it.left, true);
    self.visit_for_statement_left(&it.left);
    self.visit_expression(&it.right);
    self.check_statement_body(&it.body);
    self.with(
      |s| {
        s.break_allowed = true;
        s.continue_allowed = true;
      },
      |v| v.visit_statement(&it.body),
    );
  }

  // Functions.

  fn visit_function(&mut self, it: &Function<'a>, _flags: ScopeFlags) {
    let role = std::mem::replace(&mut self.next_function, FunctionRole::Plain);
    if let Some(id) = &it.id {
      // A function expression's name is not lexical, a declaration's is
      // not checked for `let` either.
      self.with(|s| s.lexical = false, |v| v.visit_binding_identifier(id));
    }
    let body_strict = it
      .body
      .as_ref()
      .is_some_and(|body| self.body_strict(&it.params, &body.directives));
    let (generator, is_async) = (it.generator, it.r#async);
    self.with(
      |s| {
        s.labels.clear();
        s.break_allowed = false;
        s.continue_allowed = false;
        s.lexical = false;
        match role {
          FunctionRole::Plain => s.super_property = false,
          FunctionRole::Method => s.super_property = true,
          FunctionRole::Constructor => {
            s.super_property = true;
            s.super_call = true;
          },
        }
      },
      |v| {
        if let Some(type_parameters) = &it.type_parameters {
          v.visit_ts_type_parameter_declaration(type_parameters);
        }
        if let Some(this_param) = &it.this_param {
          v.visit_ts_this_parameter(this_param);
        }
        v.with(
          |s| {
            s.yield_banned = generator;
            s.await_banned = is_async;
          },
          |v| v.visit_formal_parameters(&it.params),
        );
        if let Some(return_type) = &it.return_type {
          v.visit_ts_type_annotation(return_type);
        }
        if let Some(body) = &it.body {
          v.with(
            |s| {
              s.strict |= body_strict;
              s.yield_banned = false;
              s.await_banned = false;
            },
            |v| v.visit_function_body(body),
          );
        }
      },
    );
  }

  fn visit_arrow_function_expression(&mut self, it: &ArrowFunctionExpression<'a>) {
    let body = match &it.body {
      ArrowFunctionBody::FunctionBody(body) => Some(&**body),
      _ => None,
    };
    let body_strict = body.is_some_and(|body| self.body_strict(&it.params, &body.directives));
    let is_async = it.r#async;
    self.with(
      |s| {
        s.labels.clear();
        s.break_allowed = false;
        s.continue_allowed = false;
        s.lexical = false;
      },
      |v| {
        if let Some(type_parameters) = &it.type_parameters {
          v.visit_ts_type_parameter_declaration(type_parameters);
        }
        v.with(
          |s| {
            s.yield_banned = true;
            s.await_banned = is_async;
          },
          |v| v.visit_formal_parameters(&it.params),
        );
        if let Some(return_type) = &it.return_type {
          v.visit_ts_type_annotation(return_type);
        }
        v.with(
          |s| {
            s.strict |= body_strict;
            s.yield_banned = false;
            s.await_banned = false;
          },
          |v| v.visit_arrow_function_body(&it.body),
        );
      },
    );
  }

  fn visit_yield_expression(&mut self, it: &YieldExpression<'a>) {
    if self.state.yield_banned {
      self.report(
        "'yield' cannot be used as a parameter within generator",
        it.span,
      );
    }
    walk::walk_yield_expression(self, it);
  }

  fn visit_await_expression(&mut self, it: &AwaitExpression<'a>) {
    if self.state.await_banned {
      self.report(
        "`await` expressions cannot be used in a parameter initializer.",
        it.span,
      );
    }
    walk::walk_await_expression(self, it);
  }

  // Classes and objects.

  fn visit_class(&mut self, it: &Class<'a>) {
    self.visit_decorators(&it.decorators);
    if let Some(id) = &it.id {
      self.with(
        |s| {
          s.lexical = true;
          s.strict = true;
        },
        |v| v.visit_binding_identifier(id),
      );
    }
    self.check_class_body(it);
    self.with(
      |s| {
        s.strict = true;
        s.lexical = false;
      },
      |v| {
        if let Some(type_parameters) = &it.type_parameters {
          v.visit_ts_type_parameter_declaration(type_parameters);
        }
        if let Some(heritage) = &it.heritage {
          v.visit_class_heritage(heritage);
        }
        v.visit_ts_class_implements_list(&it.implements);
        v.with(
          |s| s.super_property = true,
          |v| v.visit_class_body(&it.body),
        );
      },
    );
  }

  fn visit_method_definition(&mut self, it: &MethodDefinition<'a>) {
    self.visit_decorators(&it.decorators);
    self.visit_property_key(&it.key);
    self.next_function = if it.kind == MethodDefinitionKind::Constructor {
      FunctionRole::Constructor
    } else {
      FunctionRole::Method
    };
    self.visit_function(&it.value, ScopeFlags::Function);
  }

  fn visit_object_property(&mut self, it: &ObjectProperty<'a>) {
    self.visit_property_key(&it.key);
    if it.shorthand {
      if let Expression::Identifier(id) = &it.value {
        if self.state.strict && matches!(id.name.as_str(), "eval" | "arguments") {
          self.report(EVAL_OR_ARGUMENTS, id.span);
        }
      }
    }
    if let (true, Expression::FunctionExpression(function)) =
      (it.method || it.kind != PropertyKind::Init, &it.value)
    {
      self.next_function = FunctionRole::Method;
      self.visit_function(function, ScopeFlags::Function);
    } else {
      self.visit_expression(&it.value);
    }
  }

  fn visit_unary_expression(&mut self, it: &UnaryExpression<'a>) {
    if it.operator == UnaryOperator::Delete {
      if let Expression::PrivateFieldExpression(field) = &it.argument {
        self.report("Expected an identifier", field.field.span);
      }
    }
    walk::walk_unary_expression(self, it);
  }

  // `super`.

  fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
    if let Expression::Super(callee) = &it.callee {
      if self.flow && !self.state.super_call {
        self.report("Invalid `super()`", callee.span);
      }
    }
    walk::walk_call_expression(self, it);
  }

  fn visit_static_member_expression(&mut self, it: &StaticMemberExpression<'a>) {
    if let Expression::Super(object) = &it.object {
      if !self.typescript && !self.state.super_property {
        self.report("Invalid access to super", object.span);
      }
    }
    walk::walk_static_member_expression(self, it);
  }

  fn visit_computed_member_expression(&mut self, it: &ComputedMemberExpression<'a>) {
    if let Expression::Super(object) = &it.object {
      if !self.typescript && !self.state.super_property {
        self.report("Invalid access to super", object.span);
      }
    }
    walk::walk_computed_member_expression(self, it);
  }
}
