//! Merge style values and emit props, attrs and legacy stylex calls.

use super::*;

/// `styleq` (the runtime `merge`). Returns the class name, inline style and debug string.
pub(crate) fn styleq(styles: &[&Obj]) -> (String, Option<Obj>, String) {
  let compiled =
    |s: &Obj| matches!(s.get("$$css"), Some(v) if !matches!(v, Val::Null | Val::Undefined));
  let mut debug = String::new();
  for style in styles.iter().rev() {
    if let Some(Val::Str(d)) = style.get("$$css") {
      debug = if debug.is_empty() {
        d.clone()
      } else {
        format!("{d}; {debug}")
      };
    }
  }
  let mut class_name = String::new();
  let mut inline: Option<Obj> = None;
  // One compiled object has unique keys and needs no set.
  let single = styles.len() <= 1 && styles.iter().all(|s| compiled(s));
  let mut defined: HashSet<&str> = if single {
    HashSet::default()
  } else {
    HashSet::with_capacity_and_hasher(styles.iter().map(|s| s.len()).sum(), Default::default())
  };
  for style in styles.iter().rev() {
    if !compiled(style) {
      let mut sub = Obj::default();
      for (prop, value) in style.iter() {
        if matches!(value, Val::Undefined) || !defined.insert(prop.as_str()) {
          continue;
        }
        if !matches!(value, Val::Null) {
          sub.insert(prop.clone(), value.clone());
        }
      }
      if !sub.is_empty() {
        inline = Some(match inline.take() {
          None => sub,
          Some(prev) => {
            sub.extend(prev);
            sub
          },
        });
      }
      continue;
    }
    let mut chunk = String::new();
    for (prop, value) in style.iter() {
      if prop == "$$css" {
        continue;
      }
      if matches!(value, Val::Str(_) | Val::Null)
        && (single || defined.insert(prop.as_str()))
        && let Val::Str(v) = value
      {
        if !chunk.is_empty() {
          chunk.push(' ');
        }
        chunk.push_str(v);
      }
    }
    if !chunk.is_empty() {
      class_name = if class_name.is_empty() {
        chunk
      } else {
        format!("{chunk} {class_name}")
      };
    }
  }
  // styleq does not dedupe class names: two keys can compile to the same class.
  (class_name, inline, debug)
}

pub(crate) fn flatten_styles<'v>(v: &'v Val, out: &mut Vec<&'v Obj>) {
  match v {
    Val::Obj(o) => out.push(o),
    Val::Arr(a) => a.iter().for_each(|x| flatten_styles(x, out)),
    _ => {},
  }
}

/// A folded result as Babel prints it (`convertObjectToAST`). Arrays become index-keyed objects.
fn as_object_literal(v: Val) -> Val {
  match v {
    Val::Arr(a) => Val::Obj(
      a.indexed()
        .map(|(i, e)| (i.to_string(), as_object_literal(e.clone())))
        .collect::<crate::value::Obj>()
        .into(),
    ),
    Val::Obj(o) => Val::Obj(
      o.iter()
        .map(|(k, e)| (k.clone(), as_object_literal(e.clone())))
        .collect::<crate::value::Obj>()
        .into(),
    ),
    v => v,
  }
}

pub(crate) fn props_val(kind: &str, styles: &[Option<&Val>]) -> Val {
  let mut s: Vec<&Obj> = vec![];
  for v in styles.iter().flatten() {
    flatten_styles(v, &mut s);
  }
  let (cn, inline, debug) = styleq(&s);
  match kind {
    "default" => Val::Str(cn),
    _ => {
      let mut o = Obj::default();
      if !cn.is_empty() {
        o.insert(
          if kind == "attrs" {
            "class".into()
          } else {
            "className".into()
          },
          Val::Str(cn),
        );
      }
      if let Some(style) = inline {
        // attrs() prints the inline style as `key:value;` text, kebab-casing non-custom properties.
        let v = if kind == "attrs" {
          let mut text = String::new();
          for (k, v) in style.iter() {
            if !text.is_empty() {
              text.push(';');
            }
            if k.starts_with("--") {
              text.push_str(k);
            } else {
              for ch in k.chars() {
                if ch.is_ascii_uppercase() {
                  text.push('-');
                  text.push(ch.to_ascii_lowercase());
                } else {
                  text.push(ch);
                }
              }
            }
            text.push(':');
            text.push_str(&crate::value::js_str(v, &|a, _| a.to_string()));
          }
          Val::Str(text)
        } else {
          Val::Obj(style.into())
        };
        o.insert("style".into(), v);
      }
      if !debug.is_empty() {
        o.insert("data-style-src".into(), Val::Str(debug));
      }
      Val::Obj(o.into())
    },
  }
}

pub(super) fn style_values<'b>(args: &'b [Arg]) -> Vec<Option<&'b Val>> {
  args
    .iter()
    .map(|a| match a {
      Arg::Style(s) => s.as_ref(),
      _ => None,
    })
    .collect()
}

/// A props result as JSX attributes: `className="x" style={...}`.
pub(super) fn make_expression<'a>(
  reads: &mut StyleReads<'_, '_, 'a>,
  code: &str,
  kind: &str,
  args: &[Arg<'_, 'a>],
) -> String {
  let tests: Vec<_> = args
    .iter()
    .filter_map(|a| {
      if let Arg::Cond(t, ..) = a {
        // Only the condition survives. The style branches become literal output.
        reads.visit_expression(t);
        let span = t.span();
        Some(crate::emit::reused_text(
          code,
          span.start as usize,
          span.end as usize,
        ))
      } else {
        None
      }
    })
    .collect();
  let mut s = String::new();
  if tests.is_empty() {
    let styles = style_values(args);
    let v = as_object_literal(props_val(kind, &styles));
    s.push('(');
    to_js(&v, &mut s);
    s.push(')');
    return s;
  }
  let n = tests.len();
  s.push_str("({");
  for i in 0..(1u32 << n) {
    let perm: Vec<bool> = (0..n).map(|j| i & (1 << j) != 0).collect();
    let mut k = 0;
    let styles: Vec<Option<&Val>> = args
      .iter()
      .map(|a| match a {
        Arg::Style(s) => s.as_ref(),
        Arg::Cond(_, p, f) => {
          let r = if perm[k] { p.as_ref() } else { f.as_ref() };
          k += 1;
          r
        },
      })
      .collect();
    let key = perm.iter().fold(0u32, |acc, b| (acc << 1) | (*b as u32));
    if i > 0 {
      s.push(',');
    }
    s.push_str(&format!("\n{key}: "));
    to_js(&as_object_literal(props_val(kind, &styles)), &mut s);
  }
  s.push_str("\n})[");
  for (i, t) in tests.iter().enumerate() {
    if i > 0 {
      s.push_str(" | ");
    }
    s.push_str(&format!("!!({t}) << {}", n - i - 1));
  }
  s.push(']');
  s
}
