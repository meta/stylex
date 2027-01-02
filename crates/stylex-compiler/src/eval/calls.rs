//! Evaluate function calls, built-ins and static closures.

use super::*;

impl<'s, 'p, 'a> Eval<'s, 'p, 'a> {
  pub(super) fn eval_args(
    &mut self,
    args: &oxc_allocator::Vec<'a, Argument<'a>>,
  ) -> Res<Option<Vec<Val>>> {
    let mut out = Vec::with_capacity(args.len());
    for a in args {
      match a {
        Argument::SpreadElement(s) => {
          self.fail(unsupported_expression("SpreadElement"), Some(sp(s.span)))?;
          return Ok(None);
        },
        a => match self.eval(a.to_expression())? {
          Some(v) => out.push(v),
          None => return Ok(None),
        },
      }
    }
    Ok(Some(out))
  }

  /// The parameter count of a closure this evaluator made, if `f` is one.
  pub(crate) fn closure_arity(&self, f: &Val) -> Option<usize> {
    match f {
      Val::Closure(owner, idx) if *owner == self.id => {
        let closure = &self.closures[*idx as usize];
        Some(if closure.binds == 0 {
          closure.params.len()
        } else {
          0
        })
      },
      _ => None,
    }
  }

  /// Calls a closure this evaluator made with no arguments (defineVars function values).
  pub(crate) fn call_no_args(&mut self, f: &Val) -> Res<Val> {
    self.call_value(f, vec![])
  }

  pub(super) fn call_value(&mut self, f: &Val, args: Vec<Val>) -> Res<Val> {
    match f {
      Val::Closure(owner, idx) if *owner == self.id => {
        let c = &self.closures[*idx as usize];
        let body_fn = c.f;
        let mut frame = HashMap::default();
        for (i, p) in c.params.iter().enumerate() {
          frame.insert(*p, args.get(i).cloned().unwrap_or(Val::Undefined));
        }
        let mut locals = c.captured.clone();
        locals.push(frame);
        // Valid: closures only come from arrows in the program this evaluator walks.
        let f: &ArrowFunctionExpression<'a> = unsafe { &*body_fn };
        let Some(body) = f.get_expression() else {
          return Err(builtins::thrown(NON_CONSTANT.into()));
        };
        let saved_locals = std::mem::replace(&mut self.locals, locals);
        let saved_deopt = self.deopt.take();
        let saved_resolving = std::mem::take(&mut self.resolving);
        let r = self.eval_fresh(body);
        self.locals = saved_locals;
        self.resolving = saved_resolving;
        let d = std::mem::replace(&mut self.deopt, saved_deopt);
        match r? {
          Some(v) => Ok(v),
          None => Err(builtins::thrown(
            d.map(|d| d.reason).unwrap_or(NON_CONSTANT.into()),
          )),
        }
      },
      Val::JsFn(id) => {
        let id = *id;
        // The callback may call this evaluator's closures (`call_closure`).
        let me: *mut Self = self;
        let _live = Live::push(self.id, me.cast());
        match call_js(id, &args) {
          Some(Ok(v)) => Ok(v),
          Some(Err(msg)) => Err(builtins::thrown(msg)),
          None => Err(builtins::thrown(
            "stylex.env functions need the JS host callback (js/main.js callJs)".into(),
          )),
        }
      },
      Val::Obj(o) if matches!(o.get("fn"), Some(Val::JsFn(_) | Val::Closure(..))) => {
        let inner = o.get("fn").cloned().unwrap();
        self.call_value(&inner, args)
      },
      _ => builtins::type_error("func.apply is not a function".into()),
    }
  }

  fn builtin_static(&mut self, obj: &str, method: Option<&str>, args: Vec<Val>) -> Res<Val> {
    if obj == "Object" && method == Some("hasOwn") && matches!(args.first(), Some(Val::Closure(..)))
    {
      return self.closure_has_own(&args[0], args.get(1));
    }
    let me: *mut Self = self;
    // Array.from on a live JS iterable can call a mapper from the compiled file.
    let _live = self.live_callback(me, &args);
    let mut call = |f: &Val, a: Vec<Val>| unsafe { (*me).call_value(f, a) };
    let ps = |f: &str, e: &str| unsafe { (*me).proxy_hash(f, e) };
    builtins::call_static(obj, method, &args, &mut call, &ps)
  }

  fn builtin_method(&mut self, this: &Val, name: &str, args: Vec<Val>) -> Res<Val> {
    if let Val::Closure(owner, idx) = this
      && *owner == self.id
    {
      // Arrow functions ignore the thisArg of call, apply and bind.
      let mut rest = args.iter().skip(1);
      return match name {
        "call" => self.call_value(this, rest.cloned().collect()),
        "apply" => self.call_value(
          this,
          self.apply_args(rest.next(), self.closures[*idx as usize].params.len())?,
        ),
        "bind" => {
          // Capture the leading parameters on a fresh closure. Later calls
          // (or another bind) supply only the remaining parameters.
          let mut bound = self.closures[*idx as usize].clone();
          bound.binds += 1;
          let n = rest.len().min(bound.params.len());
          if n > 0 {
            bound
              .captured
              .push(bound.params.drain(..n).zip(rest.cloned()).collect());
          }
          let idx = self.closures.len() as u32;
          self.closures.push(bound);
          Ok(Val::Closure(self.id, idx))
        },
        "hasOwnProperty" => self.closure_has_own(this, args.first()),
        "toString" if self.closures[*idx as usize].binds > 0 => {
          Ok(Val::Str("function () { [native code] }".into()))
        },
        "toString" => Ok(Val::Str(crate::value::CLOSURE_SOURCE.into())),
        "valueOf" => Ok(this.clone()),
        _ => builtins::type_error(format!("this.{name} is not a function")),
      };
    }
    let me: *mut Self = self;
    // A regular expression replacement can call a closure through the host.
    let _live = self.live_callback(me, &args);
    let mut call = |f: &Val, a: Vec<Val>| unsafe { (*me).call_value(f, a) };
    let ps = |f: &str, e: &str| unsafe { (*me).proxy_hash(f, e) };
    builtins::call_method(this, name, &args, &mut call, &ps)
  }

  fn closure_has_own(&self, f: &Val, key: Option<&Val>) -> Res<Val> {
    let key = js_str(key.unwrap_or(&Val::Undefined), &|file, export| {
      self.proxy_hash(file, export)
    });
    Ok(Val::Bool(!matches!(
      self.get_prop(f, &key)?,
      Val::Undefined
    )))
  }

  fn live_callback(&self, me: *mut Self, args: &[Val]) -> Option<Live> {
    matches!(args, [Val::JsObj(..), Val::Closure(..), ..]).then(|| Live::push(self.id, me.cast()))
  }

  /// Function.prototype.apply reads indexed properties, even on non-iterable objects.
  fn apply_args(&self, list: Option<&Val>, params: usize) -> Res<Vec<Val>> {
    match list {
      None | Some(Val::Null | Val::Undefined) => Ok(vec![]),
      Some(v) if v.is_primitive() => {
        builtins::type_error("CreateListFromArrayLike called on non-object".into())
      },
      Some(Val::Arr(a)) => Ok(a.elements().take(params).cloned().collect()),
      Some(obj) => {
        let len = to_number(&self.get_prop(obj, "length")?) as usize;
        // Supported arrows have no rest parameter. Don't allocate based on an arbitrary length.
        (0..len.min(params))
          .map(|i| self.get_prop(obj, &i.to_string()))
          .collect()
      },
    }
  }

  pub(super) fn call_js_expression(&mut self, c: &CallExpression<'a>) -> Res<Option<Val>> {
    let callee = c.callee.without_parentheses();
    let pos = c.span.start;
    // Babel calls the compiled arrow, after `styles` evaluates (it fails if the file mutates it).
    // `styles.fill(x)` itself counts as a mutation (`isMutated` counts array methods).
    if let Some(m) = callee.as_member_expression()
      && let Expression::Identifier(o) = m.object().without_parentheses()
      && let Some(prop) = m
        .static_property_name()
        .and_then(|n| n.as_str().map(String::from))
      && let Some(call) = self
        .scope
        .dyn_calls
        .get(o.name.as_str())
        .and_then(|ns| ns.get(&prop))
        .cloned()
      && self
        .scope
        .bindings
        .lookup(o.name.as_str(), o.span.start)
        .is_some_and(|b| b.scope == (0, u32::MAX) && !b.violated && !b.mutated)
    {
      let Some(args) = self.eval_args(&c.arguments)? else {
        return Ok(None);
      };
      return match call {
        DynCall::Throw(msg) => Err(builtins::thrown(msg.to_string())),
        DynCall::Run(text, at) => run_compiled_arrow(&text, at, args, self),
      };
    }
    // What Babel's `func` and `context` end up as.
    enum Func {
      Value(Val),
      Global(&'static str),
      Static(&'static str, String),
      Method(Val, String),
      UnboundNumberMethod(String),
    }
    let mut func: Option<Func> = None;
    match callee {
      Expression::Identifier(id) => {
        let name = id.name.as_str();
        if !self.scope.bindings.is_bound(name, id.span.start)
          && let Some(g) = VALID_CALLEES.iter().find(|g| **g == name)
        {
          func = Some(Func::Global(g));
        } else {
          match self.eval(callee)? {
            Some(v) => func = Some(Func::Value(v)),
            None => return self.fail(NON_CONSTANT, Some(sp(id.span))),
          }
        }
      },
      _ => {
        if let Some(m) = callee.as_member_expression() {
          let object = m.object().without_parentheses();
          let prop_ident = match m {
            MemberExpression::StaticMemberExpression(s) => Some(s.property.name.as_str()),
            _ => None,
          };
          let prop_str = match m {
            MemberExpression::ComputedMemberExpression(cm) => match &cm.expression {
              Expression::StringLiteral(s) => Some(str_of(s.value)),
              _ => None,
            },
            _ => None,
          };
          if let (Expression::Identifier(o), Some(p)) = (object, prop_ident)
            && let Some(g) = VALID_CALLEES.iter().find(|g| **g == o.name.as_str())
            && !self.scope.bindings.is_bound(o.name.as_str(), o.span.start)
            && builtins::is_valid_callee_method(g, p)
          {
            func = Some(Func::Static(g, p.to_string()));
          }
          if func.is_none()
            && let Some(p) = prop_ident
          {
            match object {
              Expression::StringLiteral(s) => {
                if is_blocked(p) {
                  return self.fail(BLOCKED_PROPERTY_ACCESS, Some(property_span(m)));
                }
                let this = Val::Str(str_of(s.value));
                if builtins::has_method(&this, p) {
                  func = Some(Func::Method(this, p.to_string()));
                }
              },
              Expression::NumericLiteral(n) => {
                if is_blocked(p) {
                  return self.fail(BLOCKED_PROPERTY_ACCESS, Some(property_span(m)));
                }
                if builtins::has_method(&Val::Num(n.value), p) {
                  func = Some(Func::UnboundNumberMethod(p.to_string()));
                }
              },
              _ => {},
            }
          }
          if func.is_none()
            && let Some(p) = prop_ident.map(String::from).or(prop_str)
          {
            // A separate `evaluate()`: a failure here is not the call's reason.
            let saved = self.deopt.take();
            let obj = self.eval_fresh(m.object());
            self.deopt = saved;
            if let Some(obj) = obj? {
              if is_blocked(&p) {
                return self.fail(BLOCKED_PROPERTY_ACCESS, Some(property_span(m)));
              }
              let own = match &obj {
                Val::Obj(o) => o.get(&p).cloned(),
                _ => None,
              };
              func = Some(match own {
                Some(v) => Func::Value(v),
                None if builtins::has_method(&obj, &p) => Func::Method(obj, p),
                None => Func::Value(self.get_prop(&obj, &p)?),
              });
            }
          }
        }
      },
    }
    let _ = pos;
    let func = match func {
      Some(Func::Value(v)) if !v.truthy() => None,
      f => f,
    };
    let Some(func) = func else {
      return self.unsupported_call(c);
    };
    let Some(args) = self.eval_args(&c.arguments)? else {
      return Ok(None);
    };
    let v = match func {
      Func::Value(f) => self.call_value(&f, args)?,
      Func::Global(g) => self.builtin_static(g, None, args)?,
      Func::Static(g, m) => self.builtin_static(g, Some(&m), args)?,
      Func::Method(this, m) => self.builtin_method(&this, &m, args)?,
      Func::UnboundNumberMethod(m) => {
        return builtins::type_error(builtins::unbound_number_method(&m));
      },
    };
    Ok(Some(v))
  }

  pub(super) fn unsupported_call(&mut self, c: &CallExpression<'a>) -> Res<Option<Val>> {
    self.fail(unsupported_expression("CallExpression"), Some(sp(c.span)))
  }
}

/// Runs a compiled dynamic style arrow on evaluated arguments, as Babel does in a props() branch.
fn run_compiled_arrow(
  text: &str,
  at: u32,
  args: Vec<Val>,
  file: &mut Eval<'_, '_, '_>,
) -> Res<Option<Val>> {
  let opts = file.opts;
  let allocator = oxc_allocator::Allocator::default();
  let src = allocator.alloc_str(&format!("const __f = {text};"));
  let ret = oxc_parser::Parser::new(&allocator, src, oxc_span::SourceType::mjs()).parse();
  let program = if ret.diagnostics.errors().next().is_none() {
    ret.program
  } else {
    // Parameter types (`(v: number) => ...`): parse it as the file is parsed, types and all.
    match crate::parse::parse(&allocator, src, opts) {
      Ok(p) => p.ret.program,
      Err(_) => return Ok(None),
    }
  };
  let Some(Statement::VariableDeclaration(d)) = program.body.first() else {
    return Ok(None);
  };
  let Some(init) = d.declarations.first().and_then(|d| d.init.as_ref()) else {
    return Ok(None);
  };
  let mut outer = move |name: &str| {
    let saved = file.deopt.take();
    let v = file.ident_at(name, oxc_span::Span::new(at, at));
    let d = std::mem::replace(&mut file.deopt, saved);
    Ok((v?, d))
  };
  let scope = crate::imports::build_scope(&program, opts);
  let mut ev = Eval::new(&scope, opts);
  ev.outer = Some(&mut outer);
  let Some(f) = ev.eval(init)? else {
    return Ok(None);
  };
  ev.call_value(&f, args).map(Some)
}
