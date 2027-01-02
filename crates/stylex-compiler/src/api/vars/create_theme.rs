//! Compile createTheme and build development theme names.

use super::*;

impl<'c> Cx<'c> {
  pub(crate) fn compile_create_theme<'p, 'a>(
    &self,
    scope: &Scope<'p, 'a>,
    c: &CallExpression<'a>,
    name: &str,
  ) -> Res<(Obj, Vec<Rule>)> {
    let mut ev = Eval::new(scope, self.opts).at(c);
    if c.arguments.len() != 2 {
      bail(&err::arg_len("createTheme", 2))?;
    }
    let Some(theme) = ev.eval(c.arguments[0].as_expression().unwrap())? else {
      bail(&err::non_static("createTheme"))?
    };
    ev.api = "createTheme";
    let overrides = static_object(
      eval_typed(&mut ev, c.arguments[1].as_expression().unwrap())?,
      "createTheme",
    )?;
    let theme_obj = match theme {
      Val::Obj(o) => std::rc::Rc::unwrap_or_clone(o),
      p @ Val::VarsProxy(..) => {
        let mut o = Obj::default();
        for k in overrides
          .keys()
          .chain(std::iter::once(&"__varGroupHash__".to_string()))
        {
          if let Some(v) = ev.get_member(&p, k) {
            o.insert(k.clone(), v);
          }
        }
        o
      },
      _ => bail(NOT_A_THEME)?,
    };
    let side = std::mem::take(&mut ev.side);
    let (mut obj, mut rules) = stylex_create_theme(&theme_obj, &overrides, self.opts)?;
    if self.opts.css.test || self.opts.css.dev {
      obj = dev_theme_class(obj, name, self.opts);
    }
    let mut all = side;
    all.append(&mut rules);
    Ok((obj, all))
  }

  pub(crate) fn create_theme<'p, 'a>(
    &mut self,
    scope: &mut Scope<'p, 'a>,
    c: &CallExpression<'a>,
    name: String,
    stmt_start: u32,
  ) -> Res<()> {
    let (obj, rules) = self.compile_create_theme(scope, c, &name)?;
    self.bind_object(scope, c.span, name, obj, rules, stmt_start)
  }
}

pub fn stylex_create_theme(
  theme_vars: &Obj,
  overrides: &Obj,
  opts: &Opts,
) -> Res<(Obj, Vec<Rule>)> {
  let Some(Val::Str(group)) = theme_vars.get("__varGroupHash__") else {
    bail(NOT_A_THEME)?
  };
  let mut keys: Vec<&String> = overrides.keys().collect();
  sort_strings(&mut keys);
  let mut by_at: IndexMap<String, Vec<String>> = IndexMap::default();
  for key in keys {
    let Some(Val::Str(var_ref)) = theme_vars.get(key) else {
      // Babel reads `themeVars[key].slice(6, -1)` and crashes on a key the theme lacks.
      bail("Cannot read properties of undefined (reading 'slice')")?
    };
    let nh = if var_ref.len() > 7 {
      &var_ref[6..var_ref.len() - 1]
    } else {
      var_ref.as_str()
    };
    let v = &overrides[key];
    let v = as_typed(v).map(|(_, x)| x).unwrap_or(v);
    collect_vars_by_at_rule(key, nh, v, &mut by_at, &[])?;
  }
  let mut ats: Vec<String> = by_at.keys().cloned().collect();
  ats.sort_by(|a, b| compare_strings_with_default_first(a, b));
  let for_hash: String = ats
    .iter()
    .map(|a| wrap_with_at_rules(&by_at[a].join(""), a))
    .collect();
  let override_class = format!("{}{}", opts.css.class_name_prefix, create_hash(&for_hash));
  let mut rules = vec![];
  for at in &ats {
    let decls = by_at[at].join("");
    let rule = format!(".{override_class}, .{override_class}:root{{{decls}}}");
    let priority = 0.4 + priority_for_at_rule(at) / 10.0;
    let suffix = if at == "default" {
      String::new()
    } else {
      format!("-{}", create_hash(at))
    };
    let ltr = if at == "default" {
      rule
    } else {
      wrap_with_at_rules(&rule, at)
    };
    rules.push((
      format!("{override_class}{suffix}"),
      Injectable::new(ltr, None, priority),
    ));
  }
  let mut out = Obj::default();
  out.insert(group.clone(), Val::Str(format!("{override_class} {group}")));
  out.insert("$$css".into(), Val::Bool(true));
  Ok((out, rules))
}

/// Babel's `test` and `dev` theme objects: a `<basename>__<name>` class first.
pub(crate) fn dev_theme_class(obj: Obj, name: &str, opts: &Opts) -> Obj {
  let file = opts.filename.as_deref().unwrap_or("UnknownFile");
  let base = std::path::Path::new(file)
    .file_name()
    .map(|f| f.to_string_lossy().into_owned())
    .unwrap_or_default();
  let base = base.split('.').next().unwrap_or("").to_string();
  let dev = format!("{base}__{name}");
  let mut out = Obj::default();
  out.insert(dev.clone(), Val::Str(dev));
  if opts.css.test {
    out.insert("$$css".into(), Val::Bool(true));
  } else {
    out.extend(obj);
  }
  out
}
