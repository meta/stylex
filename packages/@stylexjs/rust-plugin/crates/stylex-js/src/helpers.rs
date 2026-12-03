use stylex_ast::ast::views::MemberProp;
use stylex_constants::constants::{
  common::{
    MUTATING_OBJECT_METHODS, VALID_ARRAY_METHODS, VALID_CALLEES, VALID_MATH_METHODS,
    VALID_NUMBER_METHODS, VALID_OBJECT_METHODS, VALID_STRING_METHODS,
  },
  messages::INVALID_UTF8,
};
use stylex_macros::stylex_panic;
use stylex_oxc_ast::ast::{Expression as Expr, SimpleAssignmentTarget, UnaryOperator};

pub fn is_valid_callee(callee: &Expr<'_>) -> bool {
  match callee {
    Expr::Identifier(ident) => is_a_valid_callee_name(&ident.name),
    _ => false,
  }
}

/// Whether the name is an allowlisted global callee.
pub fn is_a_valid_callee_name(name: &str) -> bool {
  VALID_CALLEES.contains(name)
}

pub fn get_callee_name<'a>(callee: &Expr<'a>) -> &'a str {
  match callee {
    Expr::Identifier(ident) => ident.name.as_str(),
    _ => stylex_panic!("The function being called must be a static identifier."),
  }
}

/// Whether the method is an allowlisted static of the named global.
pub fn is_valid_callee_method_name(callee: &str, method: &str) -> bool {
  match callee {
    "String" => VALID_STRING_METHODS.contains(method),
    "Number" => VALID_NUMBER_METHODS.contains(method),
    "Math" => VALID_MATH_METHODS.contains(method),
    "Object" => VALID_OBJECT_METHODS.contains(method),
    "Array" => VALID_ARRAY_METHODS.contains(method),
    _ => false,
  }
}

/// Whether a non-computed member names an allowlisted global static.
pub fn is_valid_callee_method(callee: &str, prop: &MemberProp<'_, '_>) -> bool {
  match prop {
    MemberProp::Ident(ident_prop) => is_valid_callee_method_name(callee, &ident_prop.name),
    _ => false,
  }
}

/// Whether the member names a mutating Object method.
pub fn is_mutating_object_method(prop: &MemberProp<'_, '_>) -> bool {
  if let MemberProp::Ident(ident_prop) = prop {
    MUTATING_OBJECT_METHODS.contains(ident_prop.name.as_str())
  } else {
    false
  }
}

/// Detects assignment, update, or deletion of a member on an identifier receiver.
pub fn is_mutation_expr(expr: &Expr<'_>) -> bool {
  match expr {
    Expr::AssignmentExpression(assign)
      if assign
        .left
        .as_member_expression()
        .is_some_and(|member| member.object().is_identifier_reference()) =>
    {
      true
    },

    Expr::UpdateExpression(update)
      if matches!(
        &update.argument,
        target @ (SimpleAssignmentTarget::StaticMemberExpression(_)
          | SimpleAssignmentTarget::ComputedMemberExpression(_)
          | SimpleAssignmentTarget::PrivateFieldExpression(_))
          if target.to_member_expression().object().is_identifier_reference()
      ) =>
    {
      true
    },

    Expr::UnaryExpression(unary)
      if unary.operator == UnaryOperator::Delete
        && unary
          .argument
          .as_member_expression()
          .is_some_and(|member| member.object().is_identifier_reference()) =>
    {
      true
    },

    _ => false,
  }
}

pub fn get_method_name<'a>(prop: &MemberProp<'_, 'a>) -> &'a str {
  match prop {
    MemberProp::Ident(ident_prop) => ident_prop.name.as_str(),
    _ => stylex_panic!("The method name in a call expression must be a static identifier."),
  }
}

pub fn is_id_prop<'a>(prop: &MemberProp<'_, 'a>) -> Option<&'a str> {
  if let MemberProp::Computed(comp_prop) = prop
    && let Expr::StringLiteral(strng) = comp_prop
  {
    return Some(match strng.value.as_str() {
      Some(atom) => atom,
      None => stylex_panic!("{}", INVALID_UTF8),
    });
  }

  None
}

#[cfg(test)]
#[path = "tests/helpers_tests.rs"]
mod tests;
