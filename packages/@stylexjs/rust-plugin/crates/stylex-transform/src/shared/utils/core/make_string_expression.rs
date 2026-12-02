use stylex_ast::ast::convertors::{create_number_expr, create_string_expr};
use stylex_oxc_ast::{
  AstBuilder, DUMMY_SP,
  ast::{
    BinaryOperator, Expression as Expr, NumberBase, NumericLiteral, ObjectProperty,
    ObjectPropertyKind, PropertyKey, PropertyKind, UnaryOperator,
  },
  clone_keep,
};

use crate::{ast_ext::BuilderExt, shared::enums::data_structures::fn_result::FnResult};
use stylex_ast::ast::factories::{
  create_bin_expr, create_computed_member_expr, create_object_expression,
};

use super::{js_to_ast::convert_values_to_ast, parse_nullable_style::ResolvedArg};

fn fn_result_to_expression<'a>(b: &AstBuilder<'a>, fn_result: FnResult<'a>) -> Expr<'a> {
  match fn_result {
    FnResult::ClassName(class_name) => create_string_expr(b, &class_name),
    FnResult::Values(values) => convert_values_to_ast(b, &values),
  }
}

pub(crate) fn make_string_expression<'a>(
  b: &AstBuilder<'a>,
  values: &[ResolvedArg<'a>],
  props_like_fn: fn(&[ResolvedArg<'a>]) -> FnResult<'a>,
) -> Expr<'a> {
  let conditions = values
    .iter()
    .filter_map(|value| match value {
      ResolvedArg::ConditionalStyle(expr, _, _) => Some(*expr),
      _ => None,
    })
    .collect::<Vec<_>>();

  let Some((first_condition, rest_conditions)) = conditions.split_first() else {
    return fn_result_to_expression(b, props_like_fn(values));
  };

  let condition_permutations = gen_condition_permutations(conditions.len());

  let obj_entries = condition_permutations
    .iter()
    .map(|permutation| {
      let mut i = 0;

      let args = values
        .iter()
        .filter_map(|arg| match arg {
          ResolvedArg::StyleObject(_) => Some(arg.clone()),
          ResolvedArg::ConditionalStyle(_test, primary, fallback) => {
            let result = if permutation.get(i).unwrap_or(&false) == &true {
              primary
            } else {
              fallback
            };

            i += 1;

            result
              .as_ref()
              .map(|result| ResolvedArg::StyleObject(result.clone()))
          },
        })
        .collect::<Vec<ResolvedArg>>();

      let key = permutation
        .iter()
        .fold(0, |so_far, &b| (so_far << 1) | if b { 1 } else { 0 });

      ObjectPropertyKind::ObjectProperty(b.alloc(ObjectProperty::new(
        DUMMY_SP,
        PropertyKind::Init,
        PropertyKey::NumericLiteral(b.alloc(NumericLiteral::new(
          DUMMY_SP,
          key as f64,
          None,
          NumberBase::Decimal,
          b,
        ))),
        fn_result_to_expression(b, props_like_fn(&args)),
        false,
        false,
        false,
        b,
      )))
    })
    .collect::<Vec<ObjectPropertyKind>>();

  let obj_expressions = create_object_expression(b, obj_entries);
  let conditions_to_key = gen_bitwise_or_of_conditions(b, first_condition, rest_conditions);

  Expr::from(create_computed_member_expr(
    b,
    obj_expressions,
    conditions_to_key,
  ))
}

/// The runtime key for an author's conditions: each condition shifted to its own bit, OR-ed.
fn gen_bitwise_or_of_conditions<'a>(
  b: &AstBuilder<'a>,
  first: &Expr<'a>,
  rest: &[&Expr<'a>],
) -> Expr<'a> {
  let count = rest.len() + 1;

  // `!!condition << shift`: one bit per condition.
  let shifted = |index: usize, condition: &Expr<'a>| {
    create_bin_expr(
      b,
      BinaryOperator::ShiftLeft,
      Expr::new_unary_expression(
        DUMMY_SP,
        UnaryOperator::LogicalNot,
        Expr::new_unary_expression(
          DUMMY_SP,
          UnaryOperator::LogicalNot,
          clone_keep(condition, b.arena()),
          b,
        ),
        b,
      ),
      create_number_expr(b, (count - index - 1) as f64),
    )
  };

  let mut joined = shifted(0, first);

  for (index, condition) in rest.iter().enumerate() {
    joined = create_bin_expr(
      b,
      BinaryOperator::BitwiseOR,
      joined,
      shifted(index + 1, condition),
    );
  }

  joined
}

fn gen_condition_permutations(count: usize) -> Vec<Vec<bool>> {
  (0..2usize.pow(count as u32))
    .map(|i| (0..count).map(|j| i & (1 << j) != 0).collect())
    .collect()
}

#[cfg(test)]
#[path = "tests/make_string_expression_tests.rs"]
mod tests;
