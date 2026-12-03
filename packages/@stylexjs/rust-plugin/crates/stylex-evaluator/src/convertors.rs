use stylex_macros::{
  as_expr_or_panic, stylex_bail, stylex_panic, stylex_unimplemented, unwrap_or_panic,
};
use stylex_oxc_ast::{
  IdentLike,
  ast::{BinaryExpression, Expression as Expr, TemplateLiteral as Tpl, UnaryExpression},
  ops::{BinaryOp, UnaryOp},
};

use crate::evaluate::{Bin, binary_expr_to_num_or_str, evaluate_cached};
use crate::state::EvaluationState;
use stylex_ast::ast::convertors::{
  convert_lit_to_number, convert_lit_to_string, get_expr_from_var_decl,
};
use stylex_ast::ast::factories::create_unary_expr;
use stylex_constants::constants::messages::{ILLEGAL_PROP_VALUE, non_static_value};
use stylex_js::{coercions, operators::evaluate_bin_expr};
use stylex_state::resolution::lookup::get_var_decl_by_ident;
use stylex_state::{functions::FunctionMap, state_manager::StateManager};
use stylex_utils::node_kind::get_expr_node_kind;

pub fn expr_to_num<'a>(
  expr_num: &Expr<'a>,
  state: &mut EvaluationState<'a>,
  traversal_state: &mut StateManager<'a>,
  fns: &FunctionMap<'a>,
) -> Result<f64, anyhow::Error> {
  let result = match &expr_num {
    Expr::Identifier(ident) => match coercions::to_js_number(expr_num) {
      Some(number) => number,
      None => ident_to_number(&**ident, state, traversal_state, &FunctionMap::default()),
    },

    Expr::StringLiteral(_) | Expr::NullLiteral(_) => match coercions::to_js_number(expr_num) {
      Some(number) => number,
      None => stylex_bail!("{}", ILLEGAL_PROP_VALUE),
    },
    lit if lit.is_literal() => return convert_lit_to_number(lit),
    Expr::UnaryExpression(unary) => convert_unary_to_num(unary, state, traversal_state, fns),
    Expr::BinaryExpression(_) | Expr::LogicalExpression(_) => {
      let Some(bin) = Bin::of(expr_num) else {
        stylex_bail!(
          "Binary expression is not a number: {}",
          get_expr_node_kind(expr_num)
        )
      };
      let mut state = Box::new(EvaluationState::new(traversal_state.allocator()));

      match binary_expr_to_num_or_str(bin, &mut state, traversal_state, fns)?.as_number() {
        Some(number) => number,
        None => stylex_bail!(
          "Binary expression is not a number: {}",
          get_expr_node_kind(expr_num)
        ),
      }
    },

    _ => stylex_bail!(
      "Expression is not a number: {}",
      get_expr_node_kind(expr_num)
    ),
  };

  Result::Ok(result)
}

pub fn convert_unary_to_num<'a>(
  unary_expr: &UnaryExpression<'a>,
  state: &mut EvaluationState<'a>,
  traversal_state: &mut StateManager<'a>,
  fns: &FunctionMap<'a>,
) -> f64 {
  let arg = &unary_expr.argument;
  let op = UnaryOp::from(unary_expr.operator);

  match &op {
    UnaryOp::Minus => match expr_to_num(arg, state, traversal_state, fns) {
      Ok(result) => -result,
      Err(error) => stylex_panic!("{}", error),
    },
    UnaryOp::Plus => match expr_to_num(arg, state, traversal_state, fns) {
      Ok(result) => result,
      Err(error) => stylex_panic!("{}", error),
    },
    _ => stylex_panic!(
      "Union operation '{}' is invalid",
      get_expr_node_kind(&create_unary_expr(traversal_state.builder(), unary_expr))
    ),
  }
}

pub fn ident_to_number<'a>(
  ident: &impl IdentLike<'a>,
  state: &mut EvaluationState<'a>,
  traversal_state: &mut StateManager<'a>,
  fns: &FunctionMap<'a>,
) -> f64 {
  let var_decl = get_var_decl_by_ident(ident, traversal_state, fns);

  match &var_decl {
    Some(var_decl) => {
      let var_decl_expr = get_expr_from_var_decl(var_decl);

      match &var_decl_expr {
        Expr::BinaryExpression(_) | Expr::LogicalExpression(_) => {
          let Some(bin) = Bin::of(var_decl_expr) else {
            stylex_panic!(
              "Binary expression is not a number: {}",
              get_expr_node_kind(var_decl_expr)
            )
          };
          match binary_expr_to_num_or_str(bin, state, traversal_state, fns)
            .unwrap_or_else(|error| stylex_panic!("{}", error))
            .as_number()
          {
            Some(number) => number,
            None => stylex_panic!(
              "Binary expression is not a number: {}",
              get_expr_node_kind(var_decl_expr)
            ),
          }
        },
        Expr::UnaryExpression(unary_expr) => {
          convert_unary_to_num(unary_expr, state, traversal_state, fns)
        },
        lit if lit.is_literal() => {
          convert_lit_to_number(lit).unwrap_or_else(|error| stylex_panic!("{}", error))
        },
        _ => stylex_panic!(
          "Variable {} is not a number",
          get_expr_node_kind(var_decl_expr)
        ),
      }
    },
    None => {
      stylex_panic!("Variable {} is not declared", ident.sym())
    },
  }
}

pub fn expr_tpl_to_string<'a>(
  tpl: &Tpl<'a>,
  state: &mut EvaluationState<'a>,
  traversal_state: &mut StateManager<'a>,
  fns: &FunctionMap<'a>,
) -> String {
  let quasi_len = tpl.quasis.iter().map(|quasi| quasi.value.raw.len()).sum();
  let mut tpl_str = String::with_capacity(quasi_len);

  for (i, quasi) in tpl.quasis.iter().enumerate() {
    tpl_str.push_str(quasi.value.raw.as_str());

    if i < tpl.expressions.len() {
      match &tpl.expressions[i] {
        Expr::Identifier(ident) => {
          let ident = get_var_decl_by_ident(&**ident, traversal_state, fns);

          match ident {
            Some(var_decl) => {
              let var_decl_expr = get_expr_from_var_decl(var_decl);

              let value = match &var_decl_expr {
                lit if lit.is_literal() => match convert_lit_to_string(lit) {
                  Some(s) => s,
                  None => stylex_panic!("{}", ILLEGAL_PROP_VALUE),
                },
                _ => stylex_panic!("{}", ILLEGAL_PROP_VALUE),
              };

              tpl_str.push_str(value.as_str());
            },
            None => stylex_panic!("{}", non_static_value("expr_tpl_to_string")),
          }
        },
        Expr::BinaryExpression(bin) => tpl_str.push_str(
          transform_bin_expr_to_number(bin, state, traversal_state, fns)
            .to_string()
            .as_str(),
        ),
        lit if lit.is_literal() => tpl_str.push_str(&match convert_lit_to_string(lit) {
          Some(s) => s,
          None => stylex_panic!("{}", ILLEGAL_PROP_VALUE),
        }),
        _ => stylex_unimplemented!(
          "TPL expression: {}",
          get_expr_node_kind(&tpl.expressions[i])
        ),
      }
    }
  }

  tpl_str
}

pub fn transform_bin_expr_to_number<'a>(
  bin: &BinaryExpression<'a>,
  state: &mut EvaluationState<'a>,
  traversal_state: &mut StateManager<'a>,
  fns: &FunctionMap<'a>,
) -> f64 {
  let op = BinaryOp::from(bin.operator);
  let Some(left) = evaluate_cached(&bin.left, state, traversal_state, fns) else {
    {
      stylex_panic!(
        "Left expression is not a number: {}",
        get_expr_node_kind(&bin.left)
      )
    }
  };

  let Some(right) = evaluate_cached(&bin.right, state, traversal_state, fns) else {
    {
      stylex_panic!(
        "Right expression is not a number: {}",
        get_expr_node_kind(&bin.right)
      )
    }
  };

  let left_expr = as_expr_or_panic!(left, "Left argument not expression");
  let right_expr = as_expr_or_panic!(right, "Right argument not expression");

  let left = unwrap_or_panic!(expr_to_num(left_expr, state, traversal_state, fns));
  let right = unwrap_or_panic!(expr_to_num(right_expr, state, traversal_state, fns));

  evaluate_bin_expr(op, left, right)
}
