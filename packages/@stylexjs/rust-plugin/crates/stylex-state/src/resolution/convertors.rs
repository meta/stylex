//! What a declaration spells, read back as a string or an expression.

use stylex_ast::ast::convertors::{convert_lit_to_string, get_expr_from_var_decl};
use stylex_constants::constants::messages::{ILLEGAL_PROP_VALUE, VAR_DECL_INIT_REQUIRED};
use stylex_macros::stylex_panic;
use stylex_oxc_ast::{
  IdentLike,
  allocator::Box as ArenaBox,
  ast::{Expression as Expr, IdentifierReference as Ident, TemplateLiteral as Tpl},
  clone_keep,
};
use stylex_structures::raw_value::TRawValue;

use crate::{
  functions::FunctionMap, resolution::lookup::get_var_decl_by_ident, state_manager::StateManager,
};

pub fn convert_expr_to_str<'a>(
  expr_string: &Expr<'a>,
  state: &mut StateManager<'a>,
  functions: &FunctionMap<'a>,
) -> Option<String> {
  match &expr_string {
    Expr::Identifier(ident) => ident_to_string(&**ident, state, functions),
    lit if lit.is_literal() => convert_lit_to_string(lit),
    _ => None,
  }
}

fn ident_to_string<'a>(
  ident: &impl IdentLike<'a>,
  state: &mut StateManager<'a>,
  functions: &FunctionMap<'a>,
) -> Option<String> {
  let var_decl = get_var_decl_by_ident(ident, state, functions);

  match &var_decl {
    Some(var_decl) => match get_expr_from_var_decl(var_decl) {
      Expr::Identifier(ident) => ident_to_string(&**ident, state, functions),
      lit if lit.is_literal() => convert_lit_to_string(lit),
      _ => None,
    },
    None => None,
  }
}

/// The initializer of the declaration `ident` reads, as an arena clone (contexts kept).
#[inline]
pub fn convert_ident_to_expr<'a>(
  ident: &Ident<'a>,
  state: &mut StateManager<'a>,
  functions: &FunctionMap<'a>,
) -> Expr<'a> {
  match get_var_decl_by_ident(ident, state, functions) {
    Some(var_decl) => clone_keep(get_expr_from_var_decl(var_decl), state.allocator()),
    _ => {
      stylex_panic!("{}", ILLEGAL_PROP_VALUE)
    },
  }
}

/// A copy of `tpl` with each identifier interpolation replaced by the initializer it reads.
pub fn handle_tpl_to_expression<'a>(
  tpl: &Tpl<'a>,
  state: &mut StateManager<'a>,
  functions: &FunctionMap<'a>,
) -> Expr<'a> {
  let allocator = state.allocator();
  let mut tpl = clone_keep(tpl, allocator);

  for expr in tpl.expressions.iter_mut() {
    if let Expr::Identifier(ident) = &*expr {
      let var_decl = get_var_decl_by_ident(&**ident, state, functions);

      if let Some(var_decl) = &var_decl {
        *expr = match var_decl.init.as_ref() {
          Some(init) => clone_keep(init, allocator),
          None => stylex_panic!("{}", VAR_DECL_INIT_REQUIRED),
        };
      }
    };
  }

  Expr::TemplateLiteral(ArenaBox::new_in(tpl, &allocator))
}

pub fn convert_lit_to_raw_value(lit: &Expr<'_>) -> Option<TRawValue> {
  match lit {
    Expr::NumericLiteral(num) => Some(TRawValue::Number(num.value)),
    _ => convert_lit_to_string(lit).map(TRawValue::String),
  }
}
