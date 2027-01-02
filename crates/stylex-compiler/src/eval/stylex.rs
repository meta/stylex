//! Select the StyleX helpers available in each visitor, then delegate to the API implementation.

use super::*;
use crate::api::when_markers::{marker, when_call};

impl<'s, 'p, 'a> Eval<'s, 'p, 'a> {
  pub(super) fn call(&mut self, c: &CallExpression<'a>) -> Res<Option<Val>> {
    if let Some(f) = self
      .scope
      .helper(&c.callee, "when")
      .filter(|_| self.api == "create")
    {
      let Some(args) = self.eval_args(&c.arguments)? else {
        return Ok(None);
      };
      let Some(Val::Str(pseudo)) = args.first() else {
        return self.unsupported_call(c);
      };
      let m = match args.get(1) {
        None | Some(Val::Undefined | Val::Null) => stylex_css::utils::when::Marker {
          class_name_prefix: Some(self.opts.css.class_name_prefix.clone()),
          ..Default::default()
        },
        Some(m) => marker(m, self),
      };
      let r = when_call(f, pseudo, &m);
      return match r {
        Ok(s) => Ok(Some(Val::Str(s))),
        // host: Babel throws when() selector errors as plain errors (no frame).
        Err(e) => crate::diagnostics::plain(crate::diagnostics::bail(&e)),
      };
    }
    let api = self
      .scope
      .api(&c.callee)
      .filter(|a| {
        self.helper_allowed(a) || self.compiled_before(a, c) || self.marker_replaced(a, c)
      })
      .map(String::from);
    match api.as_deref() {
      Some("unstable_conditional") => {
        let Some(ex) = c.arguments.first().and_then(|a| a.as_expression()) else {
          return self.unsupported_call(c);
        };
        return self.eval(ex);
      },
      Some("defaultMarker") => return Ok(Some(self.default_marker())),
      Some("firstThatWorks") => {
        let Some(args) = self.eval_args(&c.arguments)? else {
          return Ok(None);
        };
        return Ok(Some(css::first_that_works(args)));
      },
      Some("positionTry") => {
        return self.rule_helper(
          "positionTry",
          c,
          crate::api::position_try::stylex_position_try,
        );
      },
      Some("keyframes") => {
        return self.rule_helper("keyframes", c, crate::api::keyframes::stylex_keyframes);
      },
      _ => {},
    }
    if self.types_calls
      && let Some(name) = self.scope.helper(&c.callee, "types")
    {
      let Some(arg) = c.arguments.first().and_then(|a| a.as_expression()) else {
        return self.unsupported_call(c);
      };
      let Some(v) = self.eval(arg)? else {
        return Ok(None);
      };
      return match crate::api::vars::make_type(name, &v) {
        Some(t) => Ok(Some(t)),
        None => self.unsupported_call(c),
      };
    }
    self.call_js_expression(c)
  }

  /// Whether Babel's visitor for `self.api` passes `helper` to `evaluate()`.
  fn helper_allowed(&self, helper: &str) -> bool {
    api_helper(self.api, helper)
  }

  /// Whether Babel has already replaced the `defaultMarker()` call `c` with its value, as its
  /// traversal does on reaching one before the API call it is compiling.
  fn marker_replaced(&self, helper: &str, c: &CallExpression<'a>) -> bool {
    helper == "defaultMarker" && self.api != "defineConsts" && c.span.end <= self.call_start
  }

  /// Evaluates the arguments of the API call `c` (see `marker_replaced`).
  pub fn at(mut self, c: &CallExpression<'a>) -> Self {
    self.call_start = c.span.start;
    self
  }

  /// Whether Babel's own visitor for `helper` has already replaced `c` with its value: a
  /// `keyframes()` or `positionTry()` before the API call, the whole initializer of a binding read.
  fn compiled_before(&self, helper: &str, c: &CallExpression<'a>) -> bool {
    matches!(helper, "keyframes" | "positionTry")
      && self.binding_call == Some(c.span)
      && c.span.end <= self.call_start
  }

  /// The argument of a `keyframes()` or `positionTry()` call. One that Babel compiled before
  /// (see `compiled_before`) is evaluated as that declaration's own API evaluated it.
  fn eval_api_arg(&mut self, api: &'static str, c: &CallExpression<'a>) -> Res<Option<Val>> {
    let Some(ex) = c.arguments.first().and_then(|a| a.as_expression()) else {
      return self.unsupported_call(c);
    };
    if !self.compiled_before(api, c) {
      return self.eval(ex);
    }
    let outer = (self.api, self.call_start);
    (self.api, self.call_start) = (api, c.span.start);
    let v = self.eval(ex);
    (self.api, self.call_start) = outer;
    // Babel's own compile of that declaration has already failed.
    if let Ok(None) = v {
      return crate::diagnostics::bail_at(&crate::diagnostics::non_static(api), sp(c.span));
    }
    v
  }

  pub(super) fn default_marker(&self) -> Val {
    let m = format!("{}-default-marker", self.opts.css.class_name_prefix);
    let mut o = Obj::default();
    o.insert(m.clone(), Val::Str(m));
    o.insert("$$css".into(), Val::Bool(true));
    Val::Obj(o.into())
  }

  fn rule_helper(
    &mut self,
    api: &'static str,
    c: &CallExpression<'a>,
    compile: fn(&Obj, &Opts) -> Res<(String, css::Injectable)>,
  ) -> Res<Option<Val>> {
    let Some(v) = self.eval_api_arg(api, c)? else {
      return Ok(None);
    };
    let Val::Obj(obj) = v else {
      return self.unsupported_call(c);
    };
    let (name, rule) = compile(&obj, self.opts)?;
    // An earlier declaration already emitted the rule when read through a binding.
    if self.helper_allowed(api) && !self.side.iter().any(|(n, _)| n == &name) {
      self.side.push((name.clone(), rule));
    }
    Ok(Some(Val::Str(name)))
  }
}

/// Whether Babel's visitor for `api` passes `helper` to `evaluate()`.
fn api_helper(api: &str, helper: &str) -> bool {
  match api {
    "create" => matches!(
      helper,
      "firstThatWorks" | "keyframes" | "positionTry" | "defaultMarker"
    ),
    "defineVars" | "createTheme" | "unstable_defineVarsNested" | "unstable_createThemeNested" => {
      matches!(helper, "keyframes" | "positionTry" | "unstable_conditional")
    },
    "keyframes" | "positionTry" => helper == "firstThatWorks",
    "viewTransitionClass" => matches!(helper, "firstThatWorks" | "keyframes"),
    "props" | "attrs" | "default" => helper == "defaultMarker",
    _ => false,
  }
}
