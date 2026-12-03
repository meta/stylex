//! A callback the core runs while it compiles (the legacy `debugFilePath`, an `env` value's
//! factory) may write a nearer package.json: theme imports after it are named from the
//! package as it is then, not from a lookup kept earlier in the transform.
use std::{cell::Cell, path::PathBuf, rc::Rc};

use serde_json::json;
use stylex_ast::ast::convertors::{create_number_expr, create_string_expr};
use stylex_oxc_ast::{
  FileName, SourceFile,
  testing::{bind, es_jsx, parse_program_in, test_allocator},
};
use stylex_structures::{
  import_resolver::ImportResolver,
  plugin_pass::PluginPass,
  stylex_env::{EnvEntry, EnvExpr, JSFunction},
  stylex_options::StyleXOptionsParams,
};

use crate::StyleXTransform;

#[derive(Debug)]
struct Unused;

impl ImportResolver for Unused {
  fn resolve_theme_import(&self, _import: &str, _source: &str) -> Result<Option<String>, String> {
    Ok(None)
  }
}

/// The rules a transform reports, with the callback `kind` writing `src/lib/package.json`
/// the first time it runs; `with_resolver` adds a host resolver that does nothing.
fn rules(kind: &str, with_resolver: bool) -> Vec<String> {
  let root: PathBuf = std::env::temp_dir().join(format!(
    "stylex-callback-package-{kind}-{with_resolver}-{}",
    std::process::id()
  ));
  let _ = std::fs::remove_dir_all(&root);
  std::fs::create_dir_all(root.join("src/lib")).unwrap();
  std::fs::write(root.join("package.json"), r#"{"name":"outer"}"#).unwrap();
  for file in ["a.stylex.js", "b.stylex.js"] {
    std::fs::write(root.join("src/lib").join(file), "").unwrap();
  }
  let second = match kind {
    "debug" => "export const t=stylex.create({root:{backgroundColor:b.color}});",
    _ => {
      "export const t=stylex.create({root:{padding:stylex.env.trigger,backgroundColor:b.color}});"
    },
  };
  let source: &'static str = Box::leak(
    format!(
      "import * as stylex from '@stylexjs/stylex';\nimport {{tokens as a}} from './lib/a.stylex';\nimport {{tokens as b}} from './lib/b.stylex';\nexport const s=stylex.create({{root:{{color:a.color}}}});\n{second}\n"
    )
    .into_boxed_str(),
  );
  let mut config: StyleXOptionsParams = serde_json::from_value(json!({
    "debug": kind == "debug",
    "enableDebugDataProp": true,
    "unstable_moduleResolution": {"type": "commonJS", "rootDir": root.to_str().unwrap()},
  }))
  .unwrap();
  let calls = Rc::new(Cell::new(0u32));
  let inner = root.join("src/lib/package.json");
  match kind {
    "debug" => {
      let calls = Rc::clone(&calls);
      config.debug_file_path = Some(JSFunction::new(move |b, _| {
        calls.set(calls.get() + 1);
        if calls.get() == 1 {
          std::fs::write(&inner, r#"{"name":"inner"}"#).unwrap();
        }
        create_string_expr(b, "callback-name")
      }));
    },
    _ => {
      let calls = Rc::clone(&calls);
      let mut env = indexmap::IndexMap::default();
      env.insert(
        "trigger".to_string(),
        EnvEntry::Expr(EnvExpr::new(move |b| {
          calls.set(calls.get() + 1);
          std::fs::write(&inner, r#"{"name":"inner"}"#).unwrap();
          create_number_expr(b, 4.0)
        })),
      );
      config.env = Some(env);
    },
  }
  if with_resolver {
    config.import_resolver = Some(Rc::new(Unused));
  }
  let allocator = test_allocator();
  let mut program = parse_program_in(allocator, source, es_jsx());
  bind(&program);
  let name = FileName::Real(root.join("src/app.js"));
  let pass = PluginPass {
    cwd: Some(root.clone()),
    filename: name.clone(),
  };
  let mut transform = StyleXTransform::with_params(allocator, pass, config);
  transform
    .state
    .set_input_source_file(SourceFile::new(name, source));
  transform.transform_program(&mut program);
  transform.state.replay_queued_evaluation_effects();
  let _ = std::fs::remove_dir_all(&root);
  assert!(calls.get() > 0, "the {kind} callback ran");
  transform
    .state
    .reported_rules()
    .iter()
    .map(|rule| format!("{rule:?}"))
    .collect()
}

#[test]
fn a_package_written_by_a_core_callback_names_the_next_theme_import() {
  for kind in ["debug", "env"] {
    let rules = rules(kind, false);
    // `b.stylex.js` is `inner:b.stylex.js`, as with a host resolver (which keeps no lookup).
    assert_eq!(rules, self::rules(kind, true), "{kind}");
    assert!(
      rules.iter().any(|rule| rule.contains("xl6a60t")),
      "{kind}: {rules:#?}"
    );
  }
}
