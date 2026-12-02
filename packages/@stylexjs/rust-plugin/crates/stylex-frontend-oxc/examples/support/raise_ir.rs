//! Raising captured IR nodes (`swc_ecma_ast`, as the emitter printed them) to
//! oxc nodes with the same shape: spans, `raw` text (absent on generated
//! numbers) and parentheses kept. Covers JavaScript and JSX; a class or a
//! TypeScript node makes the raise give up (`None`), and the caller counts
//! it as not raised.

use oxc_allocator::Allocator;
use oxc_ast::builder::AstBuilder;
use serde_json::Value;
use stylex_frontend_oxc::print_oxc;
use stylex_frontend_oxc::raise_ir::Raise;
use swc_core::ecma::ast as ir;
use swc_core::ecma::visit::{VisitMut, VisitMutWith};

/// Deserializes the captured `node` of `kind`, raises it and prints it with
/// the oxc printer. `None` when the node cannot be read or raised.
pub fn raise_and_print(kind: &str, mut node: Value) -> Option<anyhow::Result<String>> {
  restore_non_finite(&mut node);
  let allocator = Allocator::default();
  let r = Raise {
    ast: AstBuilder::new(&allocator),
    alloc: &allocator,
    base: 0,
    contexts: None,
  };
  macro_rules! read {
    ($t:ty) => {{
      let mut n: $t = serde_json::from_value(node).ok()?;
      n.visit_mut_with(&mut RestoreNonFinite);
      n
    }};
  }
  Some(match kind {
    "Expr" => {
      let n = read!(ir::Expr);
      print_oxc::print_expression(&r.expr(&n)?)
    },
    "Stmt" => {
      let n = read!(ir::Stmt);
      print_oxc::print_statement(&r.stmt(&n)?)
    },
    "ModuleItem" => {
      let n = read!(ir::ModuleItem);
      let stmt = match &n {
        ir::ModuleItem::Stmt(s) => r.stmt(s)?,
        ir::ModuleItem::ModuleDecl(d) => r.module_decl(d)?,
      };
      print_oxc::print_statement(&stmt)
    },
    "Decl" => {
      let n = read!(ir::Decl);
      let stmt = r.decl(&n)?;
      print_oxc::print_declaration(stmt.as_declaration()?)
    },
    "JSXAttrOrSpread" => {
      let n = read!(ir::JSXAttrOrSpread);
      print_oxc::print_jsx_attribute_item(&r.jsx_attr(&n)?)
    },
    "Pat" => {
      let n = read!(ir::Pat);
      let (pat, ty, optional) = r.pat(&n)?;
      if ty {
        return None;
      }
      print_oxc::print_binding_pattern(&pat, None, optional)
    },
    _ => return None,
  })
}

/// JSON has no non-finite numbers (serde writes `null`): take the value from
/// `raw`, else assume `Infinity` (as `print_check` does).
fn restore_non_finite(node: &mut Value) {
  match node {
    Value::Object(map) => {
      if map.get("type").and_then(Value::as_str) == Some("NumericLiteral")
        && map.get("value").is_some_and(Value::is_null)
      {
        let value = map
          .get("raw")
          .and_then(Value::as_str)
          .and_then(|raw| raw.replace('_', "").parse::<f64>().ok())
          .unwrap_or(f64::INFINITY);
        let sentinel = if value.is_nan() {
          NAN_SENTINEL
        } else if value > 0.0 {
          INF_SENTINEL
        } else {
          NEG_INF_SENTINEL
        };
        map.insert("value".into(), serde_json::json!(sentinel));
      }
      for value in map.values_mut() {
        restore_non_finite(value);
      }
    },
    Value::Array(items) => items.iter_mut().for_each(restore_non_finite),
    _ => {},
  }
}

const INF_SENTINEL: f64 = 1.234_567_890_123e-300;
const NEG_INF_SENTINEL: f64 = -1.234_567_890_123e-300;
const NAN_SENTINEL: f64 = 2.345_678_901_234e-300;

struct RestoreNonFinite;

impl VisitMut for RestoreNonFinite {
  fn visit_mut_number(&mut self, n: &mut ir::Number) {
    if n.value == INF_SENTINEL {
      n.value = f64::INFINITY;
    } else if n.value == NEG_INF_SENTINEL {
      n.value = f64::NEG_INFINITY;
    } else if n.value == NAN_SENTINEL {
      n.value = f64::NAN;
    }
  }
}
