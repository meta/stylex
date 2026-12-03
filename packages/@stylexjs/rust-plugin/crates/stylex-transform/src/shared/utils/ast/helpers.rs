use stylex_enums::top_level_expression::TopLevelExpressionKind;
use stylex_oxc_ast::{
  Atom,
  ast::{ArrowFunctionExpression, Expression as Expr, ModuleExportName},
  span::GetSpan,
  visit::{Visit, walk},
};
use stylex_structures::top_level_expression::TopLevelExpression;

use stylex_ast::ast::views::{PropName, as_key_value, prop_name};
use stylex_state::state_manager::StateManager;

/// The name of a module export name when it is an identifier (SWC's `ModuleExportName::Ident`).
fn export_ident_name<'b>(name: &'b ModuleExportName<'_>) -> Option<&'b str> {
  match name {
    ModuleExportName::IdentifierName(ident) => Some(ident.name.as_str()),
    ModuleExportName::IdentifierReference(ident) => Some(ident.name.as_str()),
    ModuleExportName::StringLiteral(_) => None,
  }
}

/// The name a top-level declarator is exported under (`export const` or a later `export { … }`).
pub(crate) fn named_export_name<'b>(
  TopLevelExpression(kind, _, variable_name): &'b TopLevelExpression<'_>,
  state: &StateManager<'_>,
) -> Option<&'b Atom> {
  let var_name = variable_name.as_ref()?;

  if matches!(kind, TopLevelExpressionKind::NamedExport) {
    return Some(var_name);
  }

  for named_export in &state.named_exports {
    for named_specifier in named_export.specifiers() {
      if export_ident_name(&named_specifier.local) == Some(var_name.as_str()) {
        // Re-exports and renames do not export this declarator under its own name. SWC left
        // `exported` empty only without `as`; oxc fills it, at the local name's span.
        let renamed = named_specifier.exported.span() != named_specifier.local.span();
        return (!named_export.has_source() && !renamed).then_some(var_name);
      }
    }
  }

  None
}

pub fn get_property_by_key<'b, 'a>(expr: &'b Expr<'a>, key: &str) -> Option<&'b Expr<'a>> {
  match expr {
    Expr::ObjectExpression(obj) => {
      for prop in &obj.properties {
        if let Some(kv) = as_key_value(prop) {
          let k = match prop_name(kv) {
            PropName::Ident(id) => Some(id.name.as_str()),
            PropName::Str(s) => s.value.as_str(),
            _ => None,
          };
          if k == Some(key) {
            return Some(&kv.value);
          }
        }
      }
      None
    },
    _ => None,
  }
}

/// Whether `expr` contains an arrow function anywhere in its subtree.
pub(crate) fn expr_contains_arrow(expr: &Expr<'_>) -> bool {
  let mut finder = ArrowFinder { found: false };
  finder.visit_expression(expr);
  finder.found
}

/// Visitor that flags the first arrow function it finds.
struct ArrowFinder {
  found: bool,
}

impl<'a> Visit<'a> for ArrowFinder {
  fn visit_arrow_function_expression(&mut self, _: &ArrowFunctionExpression<'a>) {
    self.found = true;
  }

  fn visit_expression(&mut self, expr: &Expr<'a>) {
    if self.found {
      return;
    }
    walk::walk_expression(self, expr);
  }
}

#[cfg(test)]
#[path = "tests/helpers_tests.rs"]
mod tests;
