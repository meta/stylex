//! `viewTransitionClass`.

use crate::fx::IndexMap;
use oxc_ast::ast::*;

use crate::api::{first_arg, static_object};
use crate::css::*;
use crate::diagnostics::{self as err, Res, bail};
use crate::eval::{Eval, Scope};
use crate::options::Opts;
use crate::transform::Cx;
use crate::value::{Obj, Val};
use stylex_css::utils::hash::create_hash;
use stylex_css::utils::string::dashify;

pub fn stylex_view_transition_class(styles: &Obj, opts: &Opts) -> Res<(String, Injectable)> {
  let mut strings: IndexMap<String, String> = IndexMap::default();
  for (k, style) in styles {
    // `Object.entries` of a string lists its characters; other primitives have no entries.
    let chars: Obj;
    let style = match style {
      Val::Obj(o) => o,
      Val::Str(s) => {
        chars = stylex_css::utils::lone::units(s)
          .enumerate()
          .map(|(i, u)| {
            (
              i.to_string(),
              Val::Str(stylex_css::utils::lone::from_units(&[u])),
            )
          })
          .collect();
        &chars
      },
      Val::Num(_) | Val::Bool(_) => {
        chars = Obj::default();
        &chars
      },
      _ => bail("Cannot convert undefined or null to object")?,
    };
    let pre = preprocess_flat(style, opts, false)?;
    let s: String = pre.iter().map(|(k, v)| format!("{k}:{v};")).collect();
    strings.insert(format!("::view-transition-{}", dashify(k)), s);
  }
  let joined: String = strings.iter().map(|(k, v)| format!("{k}:{v};")).collect();
  let class = format!("{}{}", opts.css.class_name_prefix, create_hash(&joined));
  let ltr: String = strings
    .iter()
    .map(|(k, v)| format!("{k}(*.{class}){{{v}}}"))
    .collect();
  Ok((class, Injectable::new(ltr, None, 1.0)))
}

impl<'c> Cx<'c> {
  pub(crate) fn compile_view_transition_class<'p, 'a>(
    &self,
    scope: &Scope<'p, 'a>,
    c: &CallExpression<'a>,
    api: &str,
  ) -> Res<(String, Vec<Rule>)> {
    let mut ev = Eval::new(scope, self.opts);
    let arg = first_arg(c, api)?;
    let style = ev.eval(arg)?;
    // Babel's viewTransitionClass knows keyframes and firstThatWorks, not positionTry.
    if ev.side.iter().any(|(n, _)| n.starts_with("--")) {
      bail(&err::non_static(api))?;
    }
    let style = static_object(style, api)?;
    if style
      .keys()
      .any(|k| !matches!(k.as_str(), "group" | "imagePair" | "old" | "new"))
    {
      bail(INVALID_PROPERTY)?;
    }
    let mut rules = std::mem::take(&mut ev.side);
    let (n, inj) = stylex_view_transition_class(&style, self.opts)?;
    rules.push((n.clone(), inj));
    Ok((n, rules))
  }
}

const INVALID_PROPERTY: &str = "Invalid property in `viewTransitionClass()` call. It may only contain group, imagePair, old, and new properties";
