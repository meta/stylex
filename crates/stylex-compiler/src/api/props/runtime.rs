//! Record which styles must survive when a props call runs at runtime.

use super::*;

impl<'x, 'c, 's, 'p, 'a> Pass2<'x, 'c, 's, 'p, 'a> {
  /// Babel's bail-out bookkeeping. Which namespaces (and nulls) a bailed call still needs.
  pub(crate) fn record_bailed(&mut self, c: &CallExpression<'a>, bail_index: Option<usize>) {
    // A spread argument is traversed like any non-member argument.
    let exprs: Vec<(Option<&Expression<'a>>, bool)> = c
      .arguments
      .iter()
      .map(|a| match a {
        Argument::SpreadElement(s) => (Some(&s.argument), true),
        a => (a.as_expression(), false),
      })
      .collect();
    self.record_bailed_args(&exprs, bail_index);
  }

  pub(crate) fn record_bailed_exprs(
    &mut self,
    exprs: &[Option<&Expression<'a>>],
    bail_index: Option<usize>,
  ) {
    let args: Vec<(Option<&Expression<'a>>, bool)> = exprs.iter().map(|e| (*e, false)).collect();
    self.record_bailed_args(&args, bail_index);
  }

  /// Arguments with a flag for spreads, whose argument is always traversed.
  fn record_bailed_args(
    &mut self,
    exprs: &[(Option<&Expression<'a>>, bool)],
    bail_index: Option<usize>,
  ) {
    let mut non_null: Option<Vec<String>> = Some(vec![]);
    for (index, (e, spread)) in exprs.iter().copied().enumerate() {
      let Some(e) = e else { continue };
      let mut col = BailCollector {
        atoms: &self.cx.atoms,
        scope: self.scope,
        opts: self.cx.opts,
        style_vars: self.reads.vars,
        nulls: &mut self.reads.nulls,
        non_null: &mut non_null,
        past_bail: bail_index.is_some_and(|b| index > b),
      };
      // Babel handles a member argument directly and traverses any other argument.
      match e.without_parentheses().as_member_expression() {
        Some(m) if !spread => col.member(m),
        _ => col.visit_expression(e),
      }
    }
  }
}

pub(crate) struct BailCollector<'k, 's, 'p, 'a> {
  atoms: &'k crate::api::atoms::Atoms,
  scope: &'s Scope<'p, 'a>,
  opts: &'s Opts,
  style_vars: &'s IndexMap<String, StyleVar>,
  nulls: &'k mut HashMap<Span, HashSet<String>>,
  non_null: &'k mut Option<Vec<String>>,
  past_bail: bool,
}

impl<'k, 's, 'p, 'a> Visit<'a> for BailCollector<'k, 's, 'p, 'a> {
  // Babel compiles `defaultMarker()` before props() folds, so no member is left to evaluate.
  fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
    if it.arguments.is_empty() && self.scope.api(&it.callee) == Some("defaultMarker") {
      return;
    }
    walk::walk_call_expression(self, it);
  }

  fn visit_member_expression(&mut self, it: &MemberExpression<'a>) {
    // Babel sees a static atom as an object literal, not a member expression.
    if self.is_static_atom(it) {
      return;
    }
    self.member(it);
    walk::walk_member_expression(self, it);
  }

  // Babel visits only the part of a chain before its first `?.` (`x.y` in `x.y?.()`).
  fn visit_chain_expression(&mut self, it: &ChainExpression<'a>) {
    // Whether a link is an optional one in Babel's AST: it or a link below it has `?.`.
    fn in_chain(e: &Expression<'_>) -> bool {
      match e {
        Expression::StaticMemberExpression(m) => m.optional || in_chain(&m.object),
        Expression::ComputedMemberExpression(m) => m.optional || in_chain(&m.object),
        Expression::PrivateFieldExpression(m) => m.optional || in_chain(&m.object),
        Expression::CallExpression(c) => c.optional || in_chain(&c.callee),
        _ => false,
      }
    }
    fn walk_link<'a>(c: &mut BailCollector<'_, '_, '_, 'a>, e: &Expression<'a>) {
      if !in_chain(e) {
        c.visit_expression(e);
        return;
      }
      match e {
        Expression::StaticMemberExpression(m) => walk_link(c, &m.object),
        Expression::ComputedMemberExpression(m) => {
          walk_link(c, &m.object);
          c.visit_expression(&m.expression);
        },
        Expression::PrivateFieldExpression(m) => walk_link(c, &m.object),
        Expression::CallExpression(call) => {
          walk_link(c, &call.callee);
          for a in &call.arguments {
            c.visit_argument(a);
          }
        },
        e => c.visit_expression(e),
      }
    }
    match &it.expression {
      ChainElement::CallExpression(call) => {
        walk_link(self, &call.callee);
        for a in &call.arguments {
          self.visit_argument(a);
        }
      },
      ChainElement::TSNonNullExpression(t) => self.visit_expression(&t.expression),
      e => {
        if let Some(m) = e.as_member_expression() {
          walk_link(self, m.object());
          if let MemberExpression::ComputedMemberExpression(cm) = m {
            self.visit_expression(&cm.expression);
          }
        }
      },
    }
  }
}

impl<'k, 's, 'p, 'a> BailCollector<'k, 's, 'p, 'a> {
  fn is_static_atom(&self, it: &MemberExpression<'a>) -> bool {
    !self.atoms.statics.is_empty()
      && self
        .atoms
        .statics
        .contains_key(&(it.span().start, it.span().end))
  }

  /// Babel's bail-out `MemberExpression` handler for one member expression.
  fn member(&mut self, it: &MemberExpression<'a>) {
    if self.is_static_atom(it) {
      return;
    }
    let style = match it.object() {
      Expression::Identifier(o) if self.scope.bindings.is_top_level(o) => {
        self.style_vars.get(o.name.as_str())
      },
      _ => None,
    };
    let prop = StyleReads::namespace(it);
    if self.past_bail {
      *self.non_null = None;
    }
    // A computed key Babel's evaluate resolves, used only for the dynamic namespace check below.
    let evaluated_key = match it {
      MemberExpression::ComputedMemberExpression(m) if prop.is_none() && style.is_some() => {
        let mut ev = Eval::new(self.scope, self.opts);
        ev.disable_imports = true;
        match ev.eval(&m.expression) {
          Ok(Some(Val::Str(s))) => Some(s),
          Ok(Some(Val::Num(n))) => Some(to_js_string(n)),
          _ => None,
        }
      },
      _ => None,
    };
    // Babel cannot evaluate a dynamic namespace or a styles object read before its declaration.
    if let Some(sv) = style
      && (it.span().start < sv.call.end
        || prop
          .as_ref()
          .or(evaluated_key.as_ref())
          .is_some_and(|p| sv.created.dyn_text.contains_key(p.as_str())))
    {
      *self.non_null = None;
    }
    if let Expression::Identifier(o) = it.object()
      && self.scope.bindings.is_top_level(o)
      && self
        .scope
        .consts
        .get(o.name.as_str())
        .is_some_and(|init| o.span.start < init.span().end)
    {
      *self.non_null = None;
    }
    let style_nn: Option<Vec<String>> = match self.non_null.as_mut() {
      None => None,
      Some(nn) => {
        let mut ev = Eval::new(self.scope, self.opts);
        ev.disable_imports = true;
        // Babel adds `Object.keys(value)` for any evaluated value that is not null or undefined.
        let keys: Option<Vec<String>> = match ev.eval_member(it) {
          Ok(Some(Val::Obj(o))) => Some(
            o.iter()
              .filter(|(_, v)| **v != Val::Null)
              .map(|(k, _)| k.clone())
              .collect(),
          ),
          Ok(Some(Val::Arr(a))) => Some(
            a.indexed()
              .filter(|(_, v)| **v != Val::Null)
              .map(|(i, _)| i.to_string())
              .collect(),
          ),
          Ok(Some(Val::Str(t))) => Some(
            (0..t.encode_utf16().count())
              .map(|i| i.to_string())
              .collect(),
          ),
          Ok(Some(Val::Bool(_) | Val::Num(_) | Val::JsFn(_) | Val::Closure(..))) => Some(vec![]),
          _ => None,
        };
        match keys {
          Some(keys) => {
            let before = nn.clone();
            nn.extend(keys);
            Some(before)
          },
          None => {
            *self.non_null = None;
            None
          },
        }
      },
    };
    // Record only the null-pruning decision. The output walk determines which
    // reads survive, including nested, optional and computed member accesses.
    if style.is_some() && prop.is_some() {
      match style_nn {
        Some(v) => {
          self.nulls.insert(it.span(), v.into_iter().collect());
        },
        None => {
          self.nulls.remove(&it.span());
        },
      }
    }
  }
}
