//! Extracts the sources the Babel plugin's tests transform, for the print
//! corpus: every template literal without substitutions passed as the first
//! argument of a `transform*(...)` call, with the second argument as options
//! when it is a plain object literal.
//!
//! cargo run --example extract_babel_sources -- <test files...> > sources.jsonl

use oxc_allocator::Allocator;
use oxc_ast::ast::{Argument, Expression, ObjectPropertyKind, PropertyKey};
use oxc_ast_visit::{Visit, walk};
use serde_json::{Map, Value, json};

struct Extract<'s> {
  file: &'s str,
  out: Vec<Value>,
}

fn literal(expr: &Expression<'_>) -> Option<Value> {
  Some(match expr {
    Expression::StringLiteral(s) => Value::String(s.value.display().to_string()),
    Expression::NumericLiteral(n) => json!(n.value),
    Expression::BooleanLiteral(b) => Value::Bool(b.value),
    Expression::NullLiteral(_) => Value::Null,
    Expression::TemplateLiteral(t) if t.expressions.is_empty() => {
      Value::String(t.quasis[0].value.cooked.as_ref()?.display().to_string())
    },
    Expression::ArrayExpression(a) => Value::Array(
      a.elements
        .iter()
        .map(|e| e.as_expression().and_then(literal))
        .collect::<Option<_>>()?,
    ),
    Expression::ObjectExpression(o) => {
      let mut map = Map::new();
      for prop in &o.properties {
        let ObjectPropertyKind::ObjectProperty(prop) = prop else {
          return None;
        };
        let key = match &prop.key {
          PropertyKey::StaticIdentifier(id) => id.name.to_string(),
          PropertyKey::StringLiteral(s) => s.value.display().to_string(),
          _ => return None,
        };
        map.insert(key, literal(&prop.value)?);
      }
      Value::Object(map)
    },
    _ => return None,
  })
}

impl<'a> Visit<'a> for Extract<'_> {
  fn visit_call_expression(&mut self, call: &oxc_ast::ast::CallExpression<'a>) {
    let is_transform =
      matches!(&call.callee, Expression::Identifier(id) if id.name.starts_with("transform"));
    if is_transform
      && let Some(Argument::TemplateLiteral(t)) = call.arguments.first()
      && t.expressions.is_empty()
      && let Some(source) = t.quasis[0].value.cooked.as_ref()
    {
      let options = call
        .arguments
        .get(1)
        .and_then(|a| a.as_expression())
        .and_then(literal)
        .unwrap_or_else(|| json!({}));
      self.out.push(
        json!({ "file": self.file, "source": source.display().to_string(), "options": options }),
      );
    }
    walk::walk_call_expression(self, call);
  }
}

fn main() {
  for file in std::env::args().skip(1) {
    let text = std::fs::read_to_string(&file).expect("read");
    let allocator = Allocator::default();
    let ret = oxc_parser::Parser::new(&allocator, &text, oxc_span::SourceType::jsx()).parse();
    let mut extract = Extract {
      file: &file,
      out: Vec::new(),
    };
    extract.visit_program(&ret.program);
    for line in extract.out {
      println!("{line}");
    }
  }
}
