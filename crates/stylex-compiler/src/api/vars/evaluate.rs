//! Evaluate variable definitions, delaying closures until the group is known.

use super::*;

/// A defineVars argument evaluated up to its function values, which Babel calls later.
pub(super) enum Pre<'b, 'a> {
  V(Val),
  Fn(&'b ArrowFunctionExpression<'a>),
  O(IndexMap<String, Pre<'b, 'a>>),
}

fn strip<'b, 'a>(mut e: &'b Expression<'a>) -> &'b Expression<'a> {
  loop {
    e = match e {
      Expression::ParenthesizedExpression(p) => &p.expression,
      Expression::TSAsExpression(p) => &p.expression,
      Expression::TSSatisfiesExpression(p) => &p.expression,
      Expression::TSNonNullExpression(p) => &p.expression,
      _ => return e,
    };
  }
}

/// Evaluates `e` like `Eval::eval`, but keeps arrow functions and understands `stylex.types`.
pub(super) fn pre_eval<'b, 'p: 'b, 'a>(
  ev: &mut Eval<'_, 'p, 'a>,
  e: &'b Expression<'a>,
) -> Res<Option<Pre<'b, 'a>>> {
  pre_eval_at(ev, e, 0)
}

fn pre_eval_at<'b, 'p: 'b, 'a>(
  ev: &mut Eval<'_, 'p, 'a>,
  e: &'b Expression<'a>,
  depth: u32,
) -> Res<Option<Pre<'b, 'a>>> {
  let e = strip(e);
  match e {
    Expression::ArrowFunctionExpression(f) => {
      let simple = f.params.items.iter().all(|p| {
        matches!(p.pattern, BindingPattern::BindingIdentifier(_)) && p.initializer.is_none()
      }) && f.params.rest.is_none();
      if f.get_expression().is_some() && simple {
        return Ok(Some(Pre::Fn(f)));
      }
      Ok(None)
    },
    // Only follow a stable, already initialized binding. Otherwise let Eval::ident_at
    // handle shadowing and report non-static reads just like any other expression.
    Expression::Identifier(id)
      if !ev.scope.values.contains_key(id.name.as_str())
        && let Some(binding) = ev.scope.bindings.lookup(id.name.as_str(), id.span.start)
        && binding.scope == (0, u32::MAX)
        && !binding.violated
        && !binding.mutated
        && id.span.start >= binding.decl.1
        && let BindKind::Var(Some(init)) = binding.kind
        && matches!(
          strip(init),
          Expression::ObjectExpression(_) | Expression::ArrowFunctionExpression(_)
        ) =>
    {
      if depth > 32 {
        return Ok(None);
      }
      pre_eval_at(ev, init, depth + 1)
    },
    Expression::CallExpression(c) => {
      // defineVars and createTheme know keyframes, positionTry, types, unstable_conditional, env.
      if matches!(
        ev.scope.api(&c.callee),
        Some("firstThatWorks" | "defaultMarker")
      ) {
        return Ok(None);
      }
      if let Some(name) = ev.scope.helper(&c.callee, "types") {
        let Some(arg) = c.arguments.first().and_then(|a| a.as_expression()) else {
          return Ok(None);
        };
        let Some(v) = ev.eval(arg)? else {
          return Ok(None);
        };
        return Ok(make_type(name, &v).map(Pre::V));
      }
      Ok(ev.eval(e)?.map(Pre::V))
    },
    Expression::ObjectExpression(o) => {
      let mut out: IndexMap<String, Pre<'b, 'a>> = IndexMap::default();
      for p in &o.properties {
        match p {
          ObjectPropertyKind::ObjectProperty(p) => {
            if p.method || p.kind != PropertyKind::Init {
              return Ok(None);
            }
            let Some(k) = ev.key_of(&p.key, p.computed)? else {
              return Ok(None);
            };
            let Some(v) = pre_eval_at(ev, &p.value, depth)? else {
              return Ok(None);
            };
            out.insert(k, v);
          },
          ObjectPropertyKind::SpreadProperty(s) => match ev.eval(&s.argument)? {
            Some(Val::Obj(m)) => {
              for (k, v) in std::rc::Rc::unwrap_or_clone(m) {
                out.insert(k, Pre::V(v));
              }
            },
            Some(Val::Null | Val::Undefined) => {},
            _ => return Ok(None),
          },
        }
      }
      // JS enumeration order: array-index keys first.
      Ok(Some(Pre::O(crate::value::js_order(out))))
    },
    _ => Ok(ev.eval(e)?.map(Pre::V)),
  }
}

/// A `Pre` as a plain value. Babel's vars helpers skip functions, so they become `undefined`.
fn pre_to_val(p: Pre) -> Option<Val> {
  match p {
    Pre::V(v) => Some(v),
    Pre::Fn(_) => Some(Val::Undefined),
    Pre::O(m) => {
      let mut o = Obj::default();
      for (k, v) in m {
        o.insert(k, pre_to_val(v)?);
      }
      Some(Val::Obj(o.into()))
    },
  }
}

/// Evaluates a style-like argument that may hold `stylex.types` calls.
pub(crate) fn eval_typed<'a>(ev: &mut Eval<'_, '_, 'a>, e: &Expression<'a>) -> Res<Option<Val>> {
  Ok(pre_eval(ev, e)?.and_then(pre_to_val))
}

impl<'s, 'p, 'a> Eval<'s, 'p, 'a> {
  fn call_var(&mut self, f: &ArrowFunctionExpression<'a>, root_key: &str) -> Res<Val> {
    if !f.params.items.is_empty() {
      bail(INVALID_FN)?;
    }
    let Some(body) = f.get_expression() else {
      bail(&err::non_static("defineVars"))?
    };
    let r = match pre_eval(self, body) {
      Ok(Some(r)) => r,
      _ => bail(&err::non_static("defineVars"))?,
    };
    match r {
      Pre::Fn(_) => bail(INVALID_FN),
      Pre::V(v) if as_typed(&v).is_some() => Ok(v),
      r => self.normalize_var(r, root_key, false),
    }
  }

  pub(super) fn normalize_var(
    &mut self,
    p: Pre<'_, 'a>,
    root_key: &str,
    allow_type: bool,
  ) -> Res<Val> {
    match p {
      Pre::Fn(f) => self.call_var(f, root_key),
      Pre::V(v) => {
        if as_typed(&v).is_some() {
          return if allow_type { Ok(v) } else { bail(INVALID_FN) };
        }
        match v {
          Val::Str(_) | Val::Num(_) | Val::Null => Ok(v),
          Val::Arr(_) => bail(ARRAY_VAR),
          Val::Obj(o) => {
            if matches!(o.get("default"), None | Some(Val::Undefined)) {
              bail(&no_default(root_key))?;
            }
            let mut out = Obj::default();
            for (k, x) in std::rc::Rc::unwrap_or_clone(o) {
              out.insert(k, self.normalize_var(Pre::V(x), root_key, false)?);
            }
            Ok(Val::Obj(out.into()))
          },
          _ => bail(INVALID_VAR),
        }
      },
      Pre::O(m) => {
        if !m.contains_key("default") || matches!(m.get("default"), Some(Pre::V(Val::Undefined))) {
          bail(&no_default(root_key))?;
        }
        let mut out = Obj::default();
        for (k, x) in m {
          out.insert(k, self.normalize_var(x, root_key, false)?);
        }
        Ok(Val::Obj(out.into()))
      },
    }
  }
}

/// Replaces closures in an evaluated defineVars value by their zero-argument results.
pub(super) fn resolve_closures<'b, 'a>(
  ev: &mut Eval<'_, '_, 'a>,
  p: Pre<'b, 'a>,
) -> Res<Pre<'b, 'a>> {
  fn val(ev: &mut Eval<'_, '_, '_>, v: Val, depth: u32) -> Res<Val> {
    match v {
      Val::Closure(..) => {
        if depth > 0 || ev.closure_arity(&v).is_none_or(|n| n > 0) {
          return bail(INVALID_FN);
        }
        let r = ev.call_no_args(&v)?;
        val(ev, r, depth + 1)
      },
      Val::Obj(o) if o.values().any(has_closure) => {
        let mut out = Obj::default();
        for (k, x) in std::rc::Rc::unwrap_or_clone(o) {
          out.insert(k, val(ev, x, depth)?);
        }
        Ok(Val::Obj(out.into()))
      },
      v => Ok(v),
    }
  }
  fn has_closure(v: &Val) -> bool {
    match v {
      Val::Closure(..) => true,
      Val::Obj(o) => o.values().any(has_closure),
      _ => false,
    }
  }
  Ok(match p {
    Pre::V(v) => Pre::V(val(ev, v, 0)?),
    Pre::O(m) => Pre::O(
      m.into_iter()
        .map(|(k, x)| Ok((k, resolve_closures(ev, x)?)))
        .collect::<Res<_>>()?,
    ),
    f => f,
  })
}
