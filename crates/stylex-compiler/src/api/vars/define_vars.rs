//! Compile defineVars and validate same-group dependencies.

use super::*;

impl<'c> Cx<'c> {
  pub(crate) fn define_vars<'p, 'a>(
    &mut self,
    scope: &mut Scope<'p, 'a>,
    c: &CallExpression<'a>,
    name: String,
    stmt_start: u32,
    file_hash_name: Option<&String>,
  ) -> Res<()> {
    let Some(file) = file_hash_name else {
      crate::diagnostics::bail_at(
        &err::no_file_hash("defineVars"),
        crate::diagnostics::NO_FRAME,
      )?
    };
    let arg = first_arg(c, "defineVars")?;
    let mut ev = Eval::for_api(scope, self.opts, "defineVars").at(c);
    ev.types_calls = true;
    let pre = match pre_eval(&mut ev, arg)? {
      Some(Pre::O(m)) => m,
      Some(Pre::V(Val::Obj(o))) => std::rc::Rc::unwrap_or_clone(o)
        .into_iter()
        .map(|(k, v)| (k, Pre::V(v)))
        .collect(),
      Some(_) => bail(&err::non_style_object("defineVars"))?,
      None => bail(&err::non_static("defineVars"))?,
    };
    // Only function values can refer back to the group. Start recording after
    // the argument has been evaluated, including for closures returned by helpers.
    ev.track_vars(file, &name);
    let mut vars = Obj::default();
    let mut deps = IndexMap::default();
    for (k, p) in pre {
      let p = resolve_closures(&mut ev, p)?;
      let v = ev.normalize_var(p, &k, true)?;
      deps.insert(k.clone(), ev.take_var_reads());
      vars.insert(k, v);
    }
    let mut all = std::mem::take(&mut ev.side);
    drop(ev);
    check_same_group_refs(&vars, deps)?;
    let (obj, mut rules) = stylex_define_vars(&vars, &format!("{file}//{name}"), self.opts)?;
    all.append(&mut rules);
    self.bind_object(scope, c.span, name, obj, all, stmt_start)
  }
}

/// Returns the vars object and the injected rules.
pub fn stylex_define_vars(vars: &Obj, export_id: &str, opts: &Opts) -> Res<(Obj, Vec<Rule>)> {
  let group = format!("{}{}", opts.css.class_name_prefix, create_hash(export_id));
  let mut out = Obj::default();
  let mut by_at: IndexMap<String, Vec<String>> = IndexMap::default();
  let mut rules = vec![];
  for (key, value) in vars {
    let nh = create_authored_or_hashed_key(&opts.css.class_name_prefix, export_id, key);
    out.insert(key.clone(), Val::Str(format!("var(--{nh})")));
    let value = match as_typed(value) {
      Some((syntax, v)) => {
        let iv = default_value(v)?;
        let ltr = format!(
          "@property --{nh} {{ syntax: \"{syntax}\"; inherits: true;{} }}",
          iv.map(|iv| format!(" initial-value: {iv}"))
            .unwrap_or_default()
        );
        rules.push((nh.clone(), Injectable::new(ltr, None, 0.0)));
        v
      },
      None => value,
    };
    collect_vars_by_at_rule(key, &nh, value, &mut by_at, &[])?;
  }
  out.insert("__varGroupHash__".into(), Val::Str(group.clone()));
  for (at, decls) in by_at {
    let suffix = if at == "default" {
      String::new()
    } else {
      format!("-{}", create_hash(&at))
    };
    let mut ltr = format!(":root, .{group}{{{}}}", decls.join(""));
    if at != "default" {
      ltr = wrap_with_at_rules(&ltr, &at);
    }
    rules.push((
      format!("{group}{suffix}"),
      Injectable::new(ltr, None, priority_for_at_rule(&at) / 10.0),
    ));
  }
  Ok((out, rules))
}

/// Checks that same-group references name group variables and have no cycle.
fn check_same_group_refs(
  vars: &Obj,
  mut deps: IndexMap<String, crate::fx::IndexSet<String>>,
) -> Res<()> {
  for (k, ds) in &deps {
    for d in ds {
      if d != "__varGroupHash__" && !vars.contains_key(d) {
        bail(&format!(
          "Unknown same-group reference \"{d}\" found while resolving \"{k}\" in defineVars()."
        ))?;
      }
    }
  }
  for ds in deps.values_mut() {
    ds.shift_remove("__varGroupHash__");
  }
  assert_no_cycles(&deps)
}

fn assert_no_cycles(deps: &IndexMap<String, crate::fx::IndexSet<String>>) -> Res<()> {
  fn visit(
    key: &str,
    deps: &IndexMap<String, crate::fx::IndexSet<String>>,
    visited: &mut crate::fx::HashSet<String>,
    stack: &mut Vec<String>,
  ) -> Res<()> {
    if let Some(i) = stack.iter().position(|k| k == key) {
      let mut cycle: Vec<String> = stack[i..].to_vec();
      cycle.push(key.to_string());
      bail(&format!(
        "Cyclic same-group references in defineVars() are not allowed: {}.",
        cycle.join(" -> ")
      ))?;
    }
    if !visited.insert(key.to_string()) {
      return Ok(());
    }
    stack.push(key.to_string());
    if let Some(ds) = deps.get(key) {
      for d in ds {
        if deps.contains_key(d) {
          visit(d, deps, visited, stack)?;
        }
      }
    }
    stack.pop();
    Ok(())
  }
  let mut visited = crate::fx::HashSet::default();
  let mut stack = vec![];
  for k in deps.keys() {
    visit(k, deps, &mut visited, &mut stack)?;
  }
  Ok(())
}
