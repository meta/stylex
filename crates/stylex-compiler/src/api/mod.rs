//! One module per StyleX API, called from pass 1 (`Cx`) and pass 2 (`Pass2`).

pub mod atoms;
pub mod consts;
pub mod create;
pub mod dynamic;
pub mod keyframes;
pub mod position_try;
pub mod props;
pub mod vars;
pub mod view_transition;
pub mod when_markers;

use oxc_ast::ast::*;

use crate::css::Rule;
use crate::diagnostics::{self as err, Res, bail};
use crate::eval::Scope;
use crate::transform::Cx;
use crate::value::{Obj, Val, js_string, to_js};

/// An argument that must evaluate to an object, with Babel's errors otherwise.
pub(crate) fn static_object(v: Option<Val>, api: &str) -> Res<std::rc::Rc<Obj>> {
  match v {
    Some(Val::Obj(o)) => Ok(o),
    Some(_) => bail(&err::non_style_object(api)),
    None => bail(&err::non_static(api)),
  }
}

pub(crate) fn first_arg<'b, 'a>(c: &'b CallExpression<'a>, name: &str) -> Res<&'b Expression<'a>> {
  if c.arguments.len() != 1 {
    bail(&err::arg_len(name, 1))?;
  }
  match c.arguments[0].as_expression() {
    Some(e) => Ok(e),
    None => bail(&err::arg_len(name, 1)),
  }
}

impl<'c> Cx<'c> {
  /// Registers `rules`, replaces the call with `obj` and binds `name` to it.
  fn bind_object(
    &mut self,
    scope: &mut Scope,
    call: Span,
    name: String,
    obj: Obj,
    rules: Vec<Rule>,
    at: u32,
  ) -> Res<()> {
    self.register(rules, at);
    let obj = Val::Obj(obj.into());
    let mut s = String::new();
    to_js(&obj, &mut s);
    self.edits.replace(call, s);
    scope.values.insert(name, obj);
    Ok(())
  }

  /// Like `bind_object`, for an API that returns a name.
  pub(crate) fn bind_name(
    &mut self,
    scope: &mut Scope,
    call: Span,
    name: String,
    value: String,
    rules: Vec<Rule>,
    at: u32,
  ) {
    self.register(rules, at);
    self.edits.replace(call, js_string(&value));
    scope.values.insert(name, Val::Str(value));
  }
}
