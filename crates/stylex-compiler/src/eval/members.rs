//! Resolve member expressions, property access and theme variable proxies.

use super::*;

pub(super) fn is_blocked(key: &str) -> bool {
  matches!(key, "constructor" | "__proto__" | "prototype")
}

/// The key of a member with a static property, borrowed from the AST when it can be.
fn static_key<'m>(m: &'m MemberExpression) -> Option<std::borrow::Cow<'m, str>> {
  use std::borrow::Cow;
  match m {
    MemberExpression::StaticMemberExpression(s) => Some(Cow::Borrowed(s.property.name.as_str())),
    MemberExpression::ComputedMemberExpression(c) => match c.expression.without_parentheses() {
      Expression::StringLiteral(s) => Some(match s.value.as_str() {
        Some(v) => Cow::Borrowed(v),
        None => Cow::Owned(str_of(s.value)),
      }),
      Expression::NumericLiteral(n) => {
        Some(Cow::Owned(stylex_css::utils::number::to_js_string(n.value)))
      },
      _ => None,
    },
    _ => None,
  }
}

/// True when `static_key` has a key for `m` (no allocation).
fn has_static_key(m: &MemberExpression) -> bool {
  match m {
    MemberExpression::StaticMemberExpression(_) => true,
    MemberExpression::ComputedMemberExpression(c) => matches!(
      c.expression.without_parentheses(),
      Expression::StringLiteral(_) | Expression::NumericLiteral(_)
    ),
    _ => false,
  }
}

pub(super) fn property_span(m: &MemberExpression) -> (u32, u32) {
  match m {
    MemberExpression::StaticMemberExpression(s) => sp(s.property.span),
    MemberExpression::ComputedMemberExpression(c) => sp(c.expression.without_parentheses().span()),
    MemberExpression::PrivateFieldExpression(p) => sp(p.field.span),
  }
}

impl<'s, 'p, 'a> Eval<'s, 'p, 'a> {
  pub(super) fn proxy_hash(&self, file: &str, export: &str) -> String {
    [
      self.opts.css.class_name_prefix.as_str(),
      &create_hash(&[file, "//", export].concat()),
    ]
    .concat()
  }

  fn proxy_get(&self, group: &std::rc::Rc<(String, String)>, key: &str) -> Val {
    let (file, export) = (group.0.as_str(), group.1.as_str());
    if let Some(reads) = &self.var_reads
      && std::rc::Rc::ptr_eq(group, &reads.group)
      && !matches!(key, "__IS_PROXY" | "__varGroupHash__" | "toString")
    {
      reads.keys.borrow_mut().insert(key.to_owned());
    }
    if key == "__varGroupHash__" {
      return Val::Str(self.proxy_hash(file, export));
    }
    if key == "__IS_PROXY" {
      return Val::Bool(true);
    }
    if key.starts_with("--") {
      return Val::Str(["var(", key, ")"].concat());
    }
    let export_id = [file, "//", export].concat();
    let name = stylex_css::utils::hash::create_authored_or_hashed_key(
      &self.opts.css.class_name_prefix,
      &export_id,
      key,
    );
    Val::Str(["var(--", &name, ")"].concat())
  }

  /// `object[key]` for objects, arrays and proxies. `None` for other values.
  pub fn get_member(&self, obj: &Val, key: &str) -> Option<Val> {
    match obj {
      Val::Obj(o) => Some(o.get(key).cloned().unwrap_or(Val::Undefined)),
      Val::Arr(a) => key
        .parse::<usize>()
        .ok()
        .map(|i| a.read(i).clone())
        .or_else(|| a.named(key).cloned()),
      Val::VarsProxy(p) => Some(self.proxy_get(p, key)),
      _ => None,
    }
  }

  /// The prototype of an object literal's value when it is not `Object.prototype`.
  fn proto_of(&self, o: &std::rc::Rc<Obj>) -> Option<Val> {
    let protos = self.scope.protos.borrow();
    if protos.is_empty() {
      return None;
    }
    protos
      .iter()
      .find(|(x, _)| std::rc::Rc::ptr_eq(x, o))
      .map(|(_, p)| p.clone())
  }

  /// Whether `Object.prototype`'s `__proto__` setter is on a chain (`None` is `Object.prototype`).
  fn proto_setter(&self, proto: &Option<Val>) -> bool {
    let mut cur = proto.clone();
    for _ in 0..10_000 {
      match cur {
        None => return true,
        Some(Val::Null) => return false,
        Some(Val::Obj(o)) => cur = self.proto_of(&o),
        // Arrays, functions and host objects inherit from `Object.prototype`.
        Some(_) => return true,
      }
    }
    false
  }

  /// `obj[key] = value` on an object literal being built.
  pub(super) fn set_key(&self, out: &mut Obj, proto: &mut Option<Val>, key: String, value: Val) {
    if key == "__proto__" && !out.contains_key("__proto__") && self.proto_setter(proto) {
      // The setter takes an object or null and ignores anything else.
      if matches!(value, Val::Null) || !value.is_primitive() {
        *proto = Some(value);
      }
      return;
    }
    // A repeated key keeps its first position and takes the last value, as in JS.
    out.insert(key, value);
  }

  pub(super) fn get_prop(&self, obj: &Val, key: &str) -> Res<Val> {
    Ok(match obj {
      Val::Undefined | Val::Null => {
        return builtins::type_error(format!(
          "Cannot read properties of {} (reading '{key}')",
          if matches!(obj, Val::Null) {
            "null"
          } else {
            "undefined"
          }
        ));
      },
      Val::Str(s) => {
        if key == "length" {
          Val::Num(stylex_css::utils::lone::units(s).count() as f64)
        } else if is_index_key(key) {
          let i: usize = key.parse().unwrap();
          stylex_css::utils::lone::units(s)
            .nth(i)
            .map(|c| Val::Str(stylex_css::utils::lone::from_units(&[c])))
            .unwrap_or(Val::Undefined)
        } else {
          Val::Undefined
        }
      },
      Val::Arr(a) => {
        if key == "length" {
          Val::Num(a.len() as f64)
        } else if is_index_key(key) {
          a.read(key.parse::<usize>().unwrap()).clone()
        } else {
          a.named(key).cloned().unwrap_or(Val::Undefined)
        }
      },
      Val::Obj(o) => match o.get(key) {
        Some(v) => v.clone(),
        None => match self.proto_of(o) {
          Some(p @ (Val::Obj(_) | Val::Arr(_))) => return self.get_prop(&p, key),
          _ => Val::Undefined,
        },
      },
      Val::VarsProxy(p) => self.proxy_get(p, key),
      // Babel's evaluated arrow is its `evaluatedFn` closure, `(...args) => {...}`.
      Val::Closure(owner, idx) if *owner == self.id => {
        let closure = &self.closures[*idx as usize];
        match key {
          "length" => Val::Num(0.0),
          "name" => Val::Str("bound ".repeat(closure.binds) + "evaluatedFn"),
          "__stylexParamCount" if closure.binds == 0 => Val::Num(closure.params.len() as f64),
          _ => Val::Undefined,
        }
      },
      // Host values are read live, as Babel reads them.
      Val::JsObj(id, _) | Val::JsFn(id) => host_op(&[
        Val::Str("get".into()),
        Val::Num(f64::from(*id)),
        Val::Str(key.into()),
      ])?,
      _ => Val::Undefined,
    })
  }

  pub(super) fn member(&mut self, m: &MemberExpression<'a>) -> Res<Option<Val>> {
    let mut chain: Vec<&MemberExpression<'a>> = vec![m];
    let mut base: &Expression<'a> = m.object();
    while let Some(inner) = base.without_parentheses().as_member_expression() {
      chain.push(inner);
      base = inner.object();
    }
    chain.reverse();
    // How many innermost levels have static keys (Babel's `getFullMemberPath`).
    let static_levels = chain.iter().take_while(|l| has_static_key(l)).count();
    let mut cur: Val;
    let mut start = 0;
    if let Some(v) = self.value_ref(base) {
      // Index a computed value in place for the first level instead of cloning it whole.
      let l = chain[0];
      let key: std::borrow::Cow<str> = match l {
        MemberExpression::ComputedMemberExpression(c) => match self.eval(&c.expression)? {
          Some(k) => self.js_str(&k).into(),
          None => return Ok(None),
        },
        _ => match static_key(l) {
          Some(k) => k,
          None => return self.fail(UNEXPECTED_MEMBER_LOOKUP, Some(property_span(l))),
        },
      };
      if is_blocked(&key) {
        return self.fail(BLOCKED_PROPERTY_ACCESS, Some(property_span(l)));
      }
      cur = self.get_prop(v, &key)?;
      start = 1;
    } else {
      cur = match self.eval(base)? {
        Some(v) => v,
        None => return Ok(None),
      };
      if let Val::VarsProxy(p) = &cur
        && static_levels >= 2
      {
        let parts: Vec<std::borrow::Cow<str>> = chain[..static_levels]
          .iter()
          .map(|l| static_key(l).unwrap())
          .collect();
        cur = self.proxy_get(p, &parts.join("."));
        start = static_levels;
      }
    }
    for l in &chain[start..] {
      let key: std::borrow::Cow<str> = match l {
        MemberExpression::ComputedMemberExpression(c) => match self.eval(&c.expression)? {
          Some(k) => self.js_str(&k).into(),
          None => return Ok(None),
        },
        MemberExpression::StaticMemberExpression(s) => s.property.name.as_str().into(),
        MemberExpression::PrivateFieldExpression(p) => {
          return self.fail(UNEXPECTED_MEMBER_LOOKUP, Some(sp(p.field.span)));
        },
      };
      if is_blocked(&key) {
        return self.fail(BLOCKED_PROPERTY_ACCESS, Some(property_span(l)));
      }
      cur = self.get_prop(&cur, &key)?;
    }
    Ok(Some(cur))
  }
}
