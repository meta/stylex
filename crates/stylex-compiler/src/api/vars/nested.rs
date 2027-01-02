//! Flatten and rebuild nested defineVars and createTheme groups.

use super::*;

impl<'c> Cx<'c> {
  pub(crate) fn define_vars_nested<'p, 'a>(
    &mut self,
    scope: &mut Scope<'p, 'a>,
    c: &CallExpression<'a>,
    name: String,
    stmt_start: u32,
    file_hash_name: Option<&String>,
    api: &str,
  ) -> Res<()> {
    let consts = api != "unstable_defineVarsNested";
    let arg = first_arg(c, api)?;
    let mut ev = Eval::for_api(
      scope,
      self.opts,
      if consts {
        "unstable_defineConstsNested"
      } else {
        "unstable_defineVarsNested"
      },
    )
    .at(c);
    let v = if consts {
      ev.eval(arg)?
    } else {
      eval_typed(&mut ev, arg)?
    };
    if consts && crate::api::consts::uses_import_or_side(scope, arg) {
      bail(&err::non_static(api))?;
    }
    let v = static_object(v, api)?;
    // Babel evaluates before it checks the file name.
    let Some(file) = file_hash_name else {
      crate::diagnostics::bail_at(&err::no_file_hash(api), crate::diagnostics::NO_FRAME)?
    };
    let mut rules = std::mem::take(&mut ev.side);
    let export_id = format!("{file}//{name}");
    let (obj, more) = if api == "unstable_defineVarsNested" {
      stylex_define_vars_nested(&v, &export_id, self.opts)?
    } else {
      crate::api::consts::stylex_define_consts_nested(&v, &export_id, self.opts)?
    };
    rules.extend(more);
    self.bind_object(scope, c.span, name, obj, rules, stmt_start)
  }

  pub(crate) fn compile_create_theme_nested<'p, 'a>(
    &self,
    scope: &Scope<'p, 'a>,
    c: &CallExpression<'a>,
    name: &str,
    api: &str,
  ) -> Res<(Obj, Vec<Rule>)> {
    if c.arguments.len() != 2 {
      bail(&err::arg_len(api, 2))?;
    }
    let mut ev = Eval::new(scope, self.opts).at(c);
    let theme = match ev.eval(c.arguments[0].as_expression().unwrap())? {
      Some(Val::Obj(o)) => o,
      // An imported group is Babel's var-group proxy. It spreads no keys and only its hash is known.
      Some(p @ Val::VarsProxy(..)) => {
        let mut o = Obj::default();
        if let Some(h) = ev.get_member(&p, "__varGroupHash__") {
          o.insert("__varGroupHash__".into(), h);
        }
        o.into()
      },
      _ => bail(&err::non_static(api))?,
    };
    if !matches!(theme.get("__varGroupHash__"), Some(Val::Str(s)) if !s.is_empty()) {
      bail("Can only override variables theme created with unstable_defineVarsNested().")?;
    }
    ev.api = "unstable_createThemeNested";
    let overrides = static_object(
      eval_typed(&mut ev, c.arguments[1].as_expression().unwrap())?,
      api,
    )?;
    let mut rules = std::mem::take(&mut ev.side);
    let (mut obj, more) = stylex_create_theme_nested(&theme, &overrides, self.opts)?;
    if self.opts.css.test || self.opts.css.dev {
      obj = dev_theme_class(obj, name, self.opts);
    }
    rules.extend(more);
    Ok((obj, rules))
  }

  pub(crate) fn create_theme_nested<'p, 'a>(
    &mut self,
    scope: &mut Scope<'p, 'a>,
    c: &CallExpression<'a>,
    name: String,
    stmt_start: u32,
    api: &str,
  ) -> Res<()> {
    let (obj, rules) = self.compile_create_theme_nested(scope, c, &name, api)?;
    self.bind_object(scope, c.span, name, obj, rules, stmt_start)
  }
}

pub(crate) fn is_vars_leaf(v: &Val) -> bool {
  if as_typed(v).is_some() {
    return true;
  }
  match v {
    Val::Str(_) => true,
    Val::Obj(o) => {
      o.contains_key("default") && o.keys().all(|k| k == "default" || k.starts_with('@'))
    },
    _ => false,
  }
}

pub(crate) fn to_vars_config_value(v: &Val) -> Val {
  if as_typed(v).is_some() {
    return v.clone();
  }
  match v {
    Val::Str(_) => v.clone(),
    Val::Obj(o) => {
      let mut r = Obj::default();
      r.insert("default".into(), Val::Str(String::new()));
      for (k, x) in o.iter() {
        r.insert(k.clone(), to_vars_config_value(x));
      }
      Val::Obj(r.into())
    },
    Val::Null | Val::Undefined => Val::Str(String::new()),
    v => Val::Str(v.to_js_string().unwrap_or_default()),
  }
}

pub fn flatten_nested(
  obj: &Obj,
  prefix: &str,
  out: &mut Obj,
  is_leaf: &dyn Fn(&Val) -> bool,
  leaf: &dyn Fn(&Val) -> Val,
) -> Res<()> {
  for (k, v) in obj {
    if k.contains('.') {
      bail(&format!(
        "Key \"{k}\" must not contain the \".\" character. Use nested objects instead of dots in key names. See: https://www.designtokens.org/tr/drafts/format/#character-restrictions"
      ))?;
    }
    let full = if prefix.is_empty() {
      k.clone()
    } else {
      format!("{prefix}.{k}")
    };
    if is_leaf(v) {
      out.insert(full, leaf(v));
    } else if let Val::Obj(inner) = v {
      flatten_nested(inner, &full, out, is_leaf, leaf)?;
    }
  }
  Ok(())
}

pub fn unflatten(flat: &Obj) -> Obj {
  let mut result = Obj::default();
  for (k, v) in flat {
    if k == "__varGroupHash__" || k == "$$css" || !k.contains('.') {
      result.insert(k.clone(), v.clone());
      continue;
    }
    let parts: Vec<&str> = k.split('.').collect();
    let mut cur = &mut result;
    for p in &parts[..parts.len() - 1] {
      let e = cur
        .entry(p.to_string())
        .or_insert_with(|| Val::Obj(Obj::default().into()));
      if !matches!(e, Val::Obj(_)) {
        *e = Val::Obj(Obj::default().into());
      }
      let Val::Obj(next) = e else { unreachable!() };
      let next = std::rc::Rc::make_mut(next);
      cur = next;
    }
    cur.insert(parts[parts.len() - 1].to_string(), v.clone());
  }
  result
}

pub fn stylex_define_vars_nested(
  vars: &Obj,
  export_id: &str,
  opts: &Opts,
) -> Res<(Obj, Vec<Rule>)> {
  let mut flat = Obj::default();
  flatten_nested(vars, "", &mut flat, &is_vars_leaf, &to_vars_config_value)?;
  let (mut out, rules) = stylex_define_vars(&flat, export_id, opts)?;
  let group = out.shift_remove("__varGroupHash__").unwrap_or(Val::Null);
  let mut nested = unflatten(&out);
  nested.insert("__varGroupHash__".into(), group);
  Ok((nested, rules))
}

pub fn stylex_create_theme_nested(
  theme: &Obj,
  overrides: &Obj,
  opts: &Opts,
) -> Res<(Obj, Vec<Rule>)> {
  let mut refs = theme.clone();
  let group = refs.shift_remove("__varGroupHash__");
  let mut flat_theme = Obj::default();
  flatten_nested(
    &refs,
    "",
    &mut flat_theme,
    &|v| matches!(v, Val::Str(_)),
    &|v| v.clone(),
  )?;
  if let Some(g) = group {
    flat_theme.insert("__varGroupHash__".into(), g);
  }
  let mut flat_overrides = Obj::default();
  flatten_nested(
    overrides,
    "",
    &mut flat_overrides,
    &is_vars_leaf,
    &|v| match as_typed(v) {
      Some((_, x)) => to_vars_config_value(x),
      None => to_vars_config_value(v),
    },
  )?;
  stylex_create_theme(&flat_theme, &flat_overrides, opts)
}
