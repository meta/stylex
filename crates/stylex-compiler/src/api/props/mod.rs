//! `props`, `attrs`, legacy `stylex()` and the `sx` prop.

use crate::fx::{HashMap, HashSet};

use crate::fx::IndexMap;
use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use oxc_span::{GetSpan, Span};

use crate::diagnostics::Res;
use crate::emit::{StyleReads, StyleVar};
use crate::eval::{Eval, Scope};
use crate::imports::BindKind;
use crate::options::{ImportSource, Opts};
use crate::transform::{Cx, Pass2};
use crate::value::{Obj, Val, js_string, to_js};
use stylex_css::utils::number::to_js_string;

mod arguments;
mod jsx;
mod output;
mod runtime;

use arguments::flatten_arg;
pub(crate) use arguments::spread_candidates;
pub(crate) use jsx::new_sx_namespace;
pub(crate) use output::props_val;
use output::{make_expression, style_values};

enum Arg<'b, 'a> {
  Style(Option<Val>),
  Cond(&'b Expression<'a>, Option<Val>, Option<Val>),
}

enum FlatArg<'b, 'a> {
  Expr(&'b Expression<'a>),
  StyleValues(&'b Obj),
  Bail,
}

impl<'x, 'c, 's, 'p, 'a> Pass2<'x, 'c, 's, 'p, 'a> {
  /// Keeps an empty call's inner comments in its folded object (`props(/* a */)` is `{/* a */}`).
  fn keep_inner_comments(&self, c: &CallExpression<'a>, text: String) -> String {
    if !c.arguments.is_empty() || text.split_whitespace().collect::<String>() != "({})" {
      return text;
    }
    let from = c
      .type_arguments
      .as_ref()
      .map_or(c.callee.span().end, |t| t.span.end) as usize;
    let end = c.span.end as usize - 1;
    let Some(open) = self.cx.code[from..end].find('(') else {
      return text;
    };
    let inner = &self.cx.code[from + open + 1..end];
    if inner.contains("/*") || inner.contains("//") {
      format!("({{{inner}}})")
    } else {
      text
    }
  }

  /// `props`, `attrs` and legacy `stylex()` calls. Returns true when handled.
  pub(crate) fn props_call(&mut self, c: &CallExpression<'a>) -> bool {
    if let Some(kind @ ("props" | "attrs" | "default")) = self.scope.api(&c.callee) {
      let merge = kind == "default";
      if merge && !matches!(c.callee.without_parentheses(), Expression::Identifier(_)) {
        return false;
      }
      let kind = kind.to_string();
      let resolved = if merge {
        self.resolve_merge_args(c)
      } else {
        self.resolve_args(c)
      };
      match resolved {
        Err(e) => self.error = Some(e),
        Ok(Ok(args)) => {
          let text = make_expression(&mut self.reads, self.cx.code, &kind, &args);
          let text = self.keep_inner_comments(c, text);
          self.cx.edits.replace(c.span, text);
          return true;
        },
        Ok(Err(bail_index)) => {
          self.record_bailed(c, bail_index);
          // Only `props`/`attrs` hoist `$$css` objects in their arguments.
          self.cx.atoms.bail_hoists.push(!merge);
          self.in_bail += 1;
          walk::walk_call_expression(self, c);
          self.in_bail -= 1;
          self.cx.atoms.bail_hoists.pop();
          return true;
        },
      }
    }
    false
  }

  pub(crate) fn text(&self, span: Span) -> &str {
    &self.cx.code[span.start as usize..span.end as usize]
  }
}
