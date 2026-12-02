//! TypeScript-only syntax removed from a module, for code frames.
//!
//! A code frame finds an expression in a reparse of the module by structural
//! equality. This visitor removes what SWC's `strip` removed from expressions
//! (type assertions, `!`, instantiation and type arguments, parameter and
//! return types, type parameters), and it moves what `strip` moved. With
//! parameter properties, `this.x = x` and the instance field initializers go
//! into the constructor after `super(...)`, because a frame takes the first
//! match in that order. Enums and namespaces are not lowered. SWC's lowering
//! inlines enum members, so SWC found no frame for `E.A` where this finds it.

use std::mem;

use stylex_oxc_ast::{
  AstBuilder, CloneKeep, DUMMY_SP,
  allocator::{Allocator, GetAllocator, TakeIn, Vec as ArenaVec},
  ast::*,
  span::Span,
  syntax::{number::NumberBase, operator::AssignmentOperator, scope::ScopeFlags},
  visit::{VisitMut, walk_mut},
};

pub(crate) struct StripTypes<'a> {
  allocator: &'a Allocator,
  /// Whether the class being visited has parameter properties.
  in_class_prop: bool,
  /// Assignments to inject into its constructor.
  in_class_prop_init: Vec<Expression<'a>>,
}

impl<'a> StripTypes<'a> {
  pub(crate) fn new(allocator: &'a Allocator) -> Self {
    Self {
      allocator,
      in_class_prop: false,
      in_class_prop_init: Vec::new(),
    }
  }

  fn builder(&self) -> AstBuilder<'a> {
    AstBuilder::new(self.allocator)
  }

  /// `this.<member> = value`, the assignment spanning `span`.
  fn assign_to_this(
    &self,
    member: MemberExpression<'a>,
    value: Expression<'a>,
    span: Span,
  ) -> Expression<'a> {
    Expression::new_assignment_expression(
      span,
      AssignmentOperator::Assign,
      AssignmentTarget::from(member),
      value,
      &self.builder(),
    )
  }

  fn this(&self) -> Expression<'a> {
    Expression::new_this_expression(DUMMY_SP, &self.builder())
  }

  /// `this.<key>` for an instance field's key, as SWC turned a `PropName` into a `MemberProp`.
  fn member_for_key(&self, key: &PropertyKey<'a>, computed: bool) -> MemberExpression<'a> {
    let b = &self.builder();
    match key {
      PropertyKey::StaticIdentifier(name) if !computed => {
        MemberExpression::new_static_member_expression(
          DUMMY_SP,
          self.this(),
          name.clone_keep(b.allocator()).unbox(),
          false,
          b,
        )
      },
      PropertyKey::PrivateIdentifier(name) => MemberExpression::new_private_field_expression(
        DUMMY_SP,
        self.this(),
        name.clone_keep(b.allocator()).unbox(),
        false,
        b,
      ),
      key => {
        // A computed key, or a string, number or bigint literal key.
        let expression = match key.as_expression() {
          Some(expression) => expression.clone_keep(b.allocator()),
          None => Expression::new_null_literal(DUMMY_SP, b),
        };
        MemberExpression::new_computed_member_expression(
          DUMMY_SP,
          self.this(),
          expression,
          false,
          b,
        )
      },
    }
  }
}

/// Whether a class element survives the strip.
fn keeps_element(element: &ClassElement<'_>) -> bool {
  match element {
    ClassElement::TSIndexSignature(_) => false,
    // Constructors are methods in oxc: an overload has no body, as SWC's `Constructor` did not.
    ClassElement::MethodDefinition(method) => {
      method.r#type != MethodDefinitionType::TSAbstractMethodDefinition
        && method.value.body.is_some()
    },
    ClassElement::PropertyDefinition(property) => {
      !property.declare && property.r#type != PropertyDefinitionType::TSAbstractPropertyDefinition
    },
    ClassElement::AccessorProperty(accessor) => {
      accessor.r#type != AccessorPropertyType::TSAbstractAccessorProperty
    },
    ClassElement::StaticBlock(_) => true,
  }
}

/// Whether a constructor parameter is a parameter property (`private x`, `readonly x`, ...).
fn is_parameter_property(param: &FormalParameter<'_>) -> bool {
  param.accessibility.is_some() || param.readonly || param.r#override
}

impl<'a> VisitMut<'a> for StripTypes<'a> {
  fn visit_class_elements(&mut self, members: &mut ArenaVec<'a, ClassElement<'a>>) {
    let saved = (
      mem::take(&mut self.in_class_prop),
      mem::take(&mut self.in_class_prop_init),
    );
    members.retain(keeps_element);
    walk_mut::walk_class_elements(self, members);
    let (in_class_prop, mut init_list) = (
      mem::replace(&mut self.in_class_prop, saved.0),
      mem::replace(&mut self.in_class_prop_init, saved.1),
    );
    if !in_class_prop {
      return;
    }
    let mut constructor = None;
    for member in members.iter_mut() {
      match member {
        ClassElement::MethodDefinition(method) if method.kind.is_constructor() => {
          constructor = Some(method);
        },
        ClassElement::PropertyDefinition(property)
          if property.value.is_some() && !property.r#static =>
        {
          let member = self.member_for_key(&property.key, property.computed);
          let Some(value) = property.value.take() else {
            continue;
          };
          init_list.push(self.assign_to_this(member, value, property.span));
        },
        _ => {},
      }
    }
    if let Some(constructor) = constructor
      && let Some(body) = constructor.value.body.as_mut()
    {
      inject_after_super(self.allocator, body, init_list);
    }
  }

  fn visit_method_definition(&mut self, method: &mut MethodDefinition<'a>) {
    if method.kind.is_constructor() {
      for param in method.value.params.items.iter_mut() {
        if !is_parameter_property(param) {
          continue;
        }
        let BindingPattern::BindingIdentifier(binding) = &param.pattern else {
          continue;
        };
        let b = &self.builder();
        let member = MemberExpression::new_static_member_expression(
          DUMMY_SP,
          self.this(),
          IdentifierName::new(binding.span, binding.name, b),
          false,
          b,
        );
        let value = Expression::new_identifier(binding.span, binding.name, b);
        self.in_class_prop = true;
        let init = self.assign_to_this(member, value, DUMMY_SP);
        self.in_class_prop_init.push(init);
        param.accessibility = None;
        param.readonly = false;
        param.r#override = false;
      }
    }
    walk_mut::walk_method_definition(self, method);
  }

  fn visit_expression(&mut self, expr: &mut Expression<'a>) {
    loop {
      let inner = match expr {
        Expression::TSAsExpression(e) => &mut e.expression,
        Expression::TSSatisfiesExpression(e) => &mut e.expression,
        Expression::TSNonNullExpression(e) => &mut e.expression,
        Expression::TSTypeAssertion(e) => &mut e.expression,
        Expression::TSInstantiationExpression(e) => &mut e.expression,
        _ => break,
      };
      *expr = inner.take_in(&self.builder());
    }
    walk_mut::walk_expression(self, expr);
  }

  fn visit_simple_assignment_target(&mut self, target: &mut SimpleAssignmentTarget<'a>) {
    loop {
      let inner = match target {
        SimpleAssignmentTarget::TSAsExpression(e) => &mut e.expression,
        SimpleAssignmentTarget::TSSatisfiesExpression(e) => &mut e.expression,
        SimpleAssignmentTarget::TSNonNullExpression(e) => &mut e.expression,
        SimpleAssignmentTarget::TSTypeAssertion(e) => &mut e.expression,
        _ => break,
      };
      if !is_simple_assignment_target(inner) {
        break;
      }
      *target = into_simple_assignment_target(inner.take_in(&self.builder()));
    }
    walk_mut::walk_simple_assignment_target(self, target);
  }

  fn visit_chain_element(&mut self, element: &mut ChainElement<'a>) {
    while let ChainElement::TSNonNullExpression(e) = element {
      let inner = &mut e.expression;
      if !matches!(inner, Expression::CallExpression(_)) && !inner.is_member_expression() {
        break;
      }
      *element = match inner.take_in(&self.builder()) {
        Expression::CallExpression(call) => ChainElement::CallExpression(call),
        member => ChainElement::from(member.into_member_expression()),
      };
    }
    walk_mut::walk_chain_element(self, element);
  }

  fn visit_formal_parameter(&mut self, param: &mut FormalParameter<'a>) {
    if matches!(param.pattern, BindingPattern::BindingIdentifier(_)) {
      param.optional = false;
    }
    param.type_annotation = None;
    walk_mut::walk_formal_parameter(self, param);
  }

  fn visit_formal_parameter_rest(&mut self, rest: &mut FormalParameterRest<'a>) {
    rest.type_annotation = None;
    walk_mut::walk_formal_parameter_rest(self, rest);
  }

  fn visit_variable_declarator(&mut self, declarator: &mut VariableDeclarator<'a>) {
    declarator.type_annotation = None;
    walk_mut::walk_variable_declarator(self, declarator);
  }

  fn visit_catch_parameter(&mut self, param: &mut CatchParameter<'a>) {
    param.type_annotation = None;
    walk_mut::walk_catch_parameter(self, param);
  }

  fn visit_function(&mut self, function: &mut Function<'a>, flags: ScopeFlags) {
    function.this_param = None;
    function.type_parameters = None;
    function.return_type = None;
    walk_mut::walk_function(self, function, flags);
  }

  fn visit_arrow_function_expression(&mut self, arrow: &mut ArrowFunctionExpression<'a>) {
    for param in arrow.params.items.iter_mut() {
      if let BindingPattern::BindingIdentifier(ident) = &mut param.pattern {
        cover_annotation(ident, param.type_annotation.as_deref());
      }
    }
    arrow.type_parameters = None;
    arrow.return_type = None;
    walk_mut::walk_arrow_function_expression(self, arrow);
  }

  fn visit_class(&mut self, class: &mut Class<'a>) {
    class.implements.clear();
    class.r#abstract = false;
    class.type_parameters = None;
    if let Some(heritage) = class.heritage.as_mut() {
      heritage.type_arguments = None;
    }
    walk_mut::walk_class(self, class);
  }

  fn visit_property_definition(&mut self, property: &mut PropertyDefinition<'a>) {
    property.type_annotation = None;
    walk_mut::walk_property_definition(self, property);
  }

  fn visit_accessor_property(&mut self, accessor: &mut AccessorProperty<'a>) {
    accessor.type_annotation = None;
    walk_mut::walk_accessor_property(self, accessor);
  }

  fn visit_call_expression(&mut self, call: &mut CallExpression<'a>) {
    call.type_arguments = None;
    walk_mut::walk_call_expression(self, call);
  }

  fn visit_new_expression(&mut self, call: &mut NewExpression<'a>) {
    call.type_arguments = None;
    walk_mut::walk_new_expression(self, call);
  }

  fn visit_tagged_template_expression(&mut self, tagged: &mut TaggedTemplateExpression<'a>) {
    tagged.type_arguments = None;
    walk_mut::walk_tagged_template_expression(self, tagged);
  }

  fn visit_jsx_opening_element(&mut self, opening: &mut JSXOpeningElement<'a>) {
    opening.type_arguments = None;
    walk_mut::walk_jsx_opening_element(self, opening);
  }
}

/// Widens an arrow parameter's `ident` over its type annotation before the annotation is
/// dropped. SWC parsed arrow parameters as expressions first, so their binding identifier
/// spanned the annotation (`c: string`), and a frame on the declaration underlines that range.
/// Function and `catch` parameters kept the name's own span.
fn cover_annotation(ident: &mut BindingIdentifier<'_>, annotation: Option<&TSTypeAnnotation<'_>>) {
  if let Some(annotation) = annotation {
    ident.span = Span::new(ident.span.start, annotation.span.end);
  }
}

/// Whether `expr` can stand as a simple assignment target.
fn is_simple_assignment_target(expr: &Expression<'_>) -> bool {
  matches!(
    expr,
    Expression::Identifier(_)
      | Expression::TSAsExpression(_)
      | Expression::TSSatisfiesExpression(_)
      | Expression::TSNonNullExpression(_)
      | Expression::TSTypeAssertion(_)
  ) || expr.is_member_expression()
}

/// `expr` as a simple assignment target; callers check [`is_simple_assignment_target`] first.
fn into_simple_assignment_target(expr: Expression<'_>) -> SimpleAssignmentTarget<'_> {
  match expr {
    Expression::Identifier(ident) => SimpleAssignmentTarget::AssignmentTargetIdentifier(ident),
    Expression::TSAsExpression(e) => SimpleAssignmentTarget::TSAsExpression(e),
    Expression::TSSatisfiesExpression(e) => SimpleAssignmentTarget::TSSatisfiesExpression(e),
    Expression::TSNonNullExpression(e) => SimpleAssignmentTarget::TSNonNullExpression(e),
    Expression::TSTypeAssertion(e) => SimpleAssignmentTarget::TSTypeAssertion(e),
    member => SimpleAssignmentTarget::from(member.into_member_expression()),
  }
}

/// SWC's `inject_after_super`: every `super(...)` call in the constructor body (not in nested
/// functions) is followed by `exprs`, as `(super(...), ...exprs)` where its value is unused and
/// `[super(...), ...exprs][0]` where it is used. Without a `super` call, `exprs` become the
/// body's first statements.
fn inject_after_super<'a>(
  allocator: &'a Allocator,
  body: &mut FunctionBody<'a>,
  exprs: Vec<Expression<'a>>,
) {
  if exprs.is_empty() {
    return;
  }

  let b = AstBuilder::new(allocator);
  let mut injector = Injector {
    allocator,
    exprs,
    ignore_return_value: false,
    injected: false,
  };

  walk_mut::walk_function_body(&mut injector, body);

  if !injector.injected {
    let previous = mem::replace(&mut body.statements, ArenaVec::new_in(&b));
    body.statements.extend(
      injector
        .exprs
        .into_iter()
        .map(|expr| Statement::new_expression_statement(DUMMY_SP, expr, &b)),
    );
    body.statements.extend(previous);
  }
}

struct Injector<'a> {
  allocator: &'a Allocator,
  exprs: Vec<Expression<'a>>,
  ignore_return_value: bool,
  injected: bool,
}

impl<'a> VisitMut<'a> for Injector<'a> {
  // Skips nested functions, methods and constructors.
  fn visit_function(&mut self, _: &mut Function<'a>, _: ScopeFlags) {}

  // Types hold no `super` call.
  fn visit_ts_type(&mut self, _: &mut TSType<'a>) {}

  fn visit_expression_statement(&mut self, node: &mut ExpressionStatement<'a>) {
    let ignore_return_value = mem::replace(&mut self.ignore_return_value, true);
    walk_mut::walk_expression_statement(self, node);
    self.ignore_return_value = ignore_return_value;
  }

  fn visit_sequence_expression(&mut self, node: &mut SequenceExpression<'a>) {
    if let Some(mut tail) = node.expressions.pop() {
      let ignore_return_value = mem::replace(&mut self.ignore_return_value, true);
      walk_mut::walk_sequence_expression(self, node);
      self.ignore_return_value = ignore_return_value;
      self.visit_expression(&mut tail);
      node.expressions.push(tail);
    }
  }

  fn visit_expression(&mut self, node: &mut Expression<'a>) {
    let ignore_return_value = self.ignore_return_value;
    if !matches!(
      node,
      Expression::ParenthesizedExpression(_) | Expression::SequenceExpression(_)
    ) {
      self.ignore_return_value = false;
    }
    walk_mut::walk_expression(self, node);
    self.ignore_return_value = ignore_return_value;

    let Expression::CallExpression(call) = node else {
      return;
    };
    if !matches!(call.callee, Expression::Super(_)) {
      return;
    }

    self.injected = true;
    let b = AstBuilder::new(self.allocator);
    let super_call = node.take_in(&b);
    let mut exprs = ArenaVec::with_capacity_in(self.exprs.len() + 1, &b);
    exprs.push(super_call);
    exprs.extend(self.exprs.iter().map(|expr| expr.clone_keep(b.allocator())));

    *node = if ignore_return_value {
      Expression::new_sequence_expression(DUMMY_SP, exprs, &b)
    } else {
      let mut elements = ArenaVec::with_capacity_in(exprs.len(), &b);
      elements.extend(exprs.into_iter().map(ArrayExpressionElement::from));
      Expression::new_computed_member_expression(
        DUMMY_SP,
        Expression::new_array_expression(DUMMY_SP, elements, &b),
        Expression::new_numeric_literal(DUMMY_SP, 0.0, None, NumberBase::Decimal, &b),
        false,
        &b,
      )
    };
  }
}

#[cfg(test)]
#[path = "tests/strip_types_test.rs"]
mod tests;
