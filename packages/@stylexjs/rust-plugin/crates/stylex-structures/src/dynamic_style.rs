use stylex_oxc_ast::ast::Expression;

/// A dynamic style's runtime expression; the node is an arena clone owned by no tree.
#[derive(Debug, Clone)]
pub struct DynamicStyle<'a> {
  pub expression: &'a Expression<'a>,
  pub key: String,
  pub var_name: String,
  pub path: String,
}
