//! Plugin options from the JSON object Node passes in. `from_json` fills Babel's defaults.

use serde_json::Value as J;
use stylex_css::enums::{
  property_validation_mode::PropertyValidationMode, style_resolution::StyleResolution,
};
use stylex_css::structures::stylex_state_options::StyleXStateOptions;

use crate::value::{Obj, Val};

#[derive(Clone, Debug)]
pub enum ImportSource {
  Plain(String),
  Named { from: String, as_: String },
}

#[derive(Clone, Debug)]
pub struct RuntimeInjection {
  pub from: String,
  pub as_: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct ModuleResolution {
  pub kind: String,
  pub root_dir: Option<String>,
  pub theme_file_extension: String,
}

#[derive(Clone)]
pub struct Opts {
  pub filename: Option<String>,
  /// Picks the parser dialect (`input.tsx`) for an unnamed file. Never used for paths or hashes.
  pub syntax_hint: Option<String>,
  /// Babel already parsed this text and raised its early errors, so `parse` skips that check.
  pub host_parsed: bool,
  pub import_sources: Vec<ImportSource>,
  pub runtime_injection: Option<RuntimeInjection>,
  pub dev_class_names: bool,
  pub debug_data_prop: bool,
  pub inlined_conditional_merge: bool,
  pub module_resolution: Option<ModuleResolution>,
  /// `stylex.env`, as plain data or a live host object (getters, proxies, class instances).
  pub env: Val,
  pub sx_prop_name: Option<String>,
  pub treeshake_compensation: bool,
  pub css: StyleXStateOptions,
  /// JS callback ids (`crate::eval::call_js`) for the resolver, canonical path and debug path.
  pub resolver_fn: Option<u32>,
  pub canonical_fn: Option<u32>,
  pub debug_file_path_fn: Option<u32>,
  /// `rewriteAliases`: rewrite `.stylex` import sources to relative paths (emit).
  pub rewrite_aliases: bool,
  /// `aliases`, normalized to lists like Babel does.
  pub aliases: Vec<(String, Vec<String>)>,
  /// `sourceMaps: true` asks for a map. Off by default unless an `inputSourceMap` is given.
  pub source_maps: bool,
  /// `inputSourceMap`. A map object or JSON, or `true` to read the file's `sourceMappingURL`.
  pub input_source_map: Option<J>,
  /// Printed-to-original line map from js/babel.js, so debug `file:line` data uses source lines.
  pub line_map: Option<Vec<(u32, u32, u32)>>,
  /// When to parse as Flow (`flow` option). See `parse.rs`.
  pub flow: crate::parse::FlowOptions,
  /// Set by js/babel.js. The output reports edits (`Output::edits`) to apply to Babel's AST.
  pub edits: bool,
  /// The host parsed the file as a script (`js/babel.js` with sourceType `script`).
  pub script: bool,
}

fn b(o: &J, k: &str, d: bool) -> bool {
  o.get(k).and_then(J::as_bool).unwrap_or(d)
}

/// `importSources` after StyleX's own two sources.
fn import_sources(o: &J) -> Vec<ImportSource> {
  let mut out = vec![
    ImportSource::Plain("@stylexjs/stylex".into()),
    ImportSource::Plain("stylex".into()),
  ];
  let Some(J::Array(a)) = o.get("importSources") else {
    return out;
  };
  for s in a {
    match s {
      J::String(s) => out.push(ImportSource::Plain(s.clone())),
      J::Object(m) => {
        if let (Some(J::String(f)), Some(J::String(a))) = (m.get("from"), m.get("as")) {
          out.push(ImportSource::Named {
            from: f.clone(),
            as_: a.clone(),
          });
        }
      },
      _ => {},
    }
  }
  out
}

/// `runtimeInjection`: `true` for StyleX's own inject module, a module name, or `{from, as}`.
fn runtime_injection(o: &J) -> Option<RuntimeInjection> {
  match o.get("runtimeInjection") {
    Some(J::Bool(true)) => Some(RuntimeInjection {
      from: "@stylexjs/stylex/lib/stylex-inject".into(),
      as_: None,
    }),
    Some(J::String(s)) => Some(RuntimeInjection {
      from: s.clone(),
      as_: None,
    }),
    Some(J::Object(m)) => m.get("from").and_then(J::as_str).map(|f| RuntimeInjection {
      from: f.into(),
      as_: m.get("as").and_then(J::as_str).map(String::from),
    }),
    _ => None,
  }
}

fn aliases(o: &J) -> Vec<(String, Vec<String>)> {
  let Some(J::Object(m)) = o.get("aliases") else {
    return vec![];
  };
  m.iter()
    .filter_map(|(k, v)| match v {
      J::String(s) => Some((k.clone(), vec![s.clone()])),
      J::Array(a) => Some((
        k.clone(),
        a.iter()
          .filter_map(|x| x.as_str().map(String::from))
          .collect(),
      )),
      _ => None,
    })
    .collect()
}

impl Opts {
  /// Sets `classNamePrefix` as `from_json` would have. Returns the previous prefix.
  pub fn set_prefix(&mut self, prefix: String) -> String {
    std::mem::replace(&mut self.css.class_name_prefix, prefix)
  }

  pub fn from_json(o: &J) -> Opts {
    let style_resolution = match o.get("styleResolution").and_then(J::as_str) {
      Some("property-specificity") => StyleResolution::PropertySpecificity,
      Some("legacy-expand-shorthands") => StyleResolution::LegacyExpandShorthands,
      _ => StyleResolution::ApplicationOrder,
    };
    let validation_mode = match o.get("propertyValidationMode").and_then(J::as_str) {
      Some("throw") => PropertyValidationMode::Throw,
      Some("warn") => PropertyValidationMode::Warn,
      _ => PropertyValidationMode::Silent,
    };
    let prefix = o
      .get("classNamePrefix")
      .and_then(J::as_str)
      .unwrap_or("x")
      .to_string();
    let module_resolution = o.get("unstable_moduleResolution").and_then(|m| {
      Some(ModuleResolution {
        kind: m.get("type")?.as_str()?.to_string(),
        root_dir: m.get("rootDir").and_then(J::as_str).map(String::from),
        theme_file_extension: m
          .get("themeFileExtension")
          .and_then(J::as_str)
          .unwrap_or(".stylex")
          .to_string(),
      })
    });
    let env = match o.get("env").map(crate::value::from_bridge_json) {
      Some(v @ (Val::Obj(_) | Val::JsObj(_, false))) => v,
      _ => Val::Obj(Obj::default().into()),
    };
    let dev = b(o, "dev", false);
    let debug = b(o, "debug", dev);
    let debug_data_prop = b(o, "enableDebugDataProp", debug);
    let css = StyleXStateOptions {
      dev,
      debug,
      test: b(o, "test", false),
      class_name_prefix: prefix,
      style_resolution,
      property_validation_mode: validation_mode,
      enable_font_size_px_to_rem: b(o, "enableFontSizePxToRem", false),
      enable_logical_styles_polyfill: b(o, "enableLogicalStylesPolyfill", false),
      enable_legacy_value_flipping: b(o, "enableLegacyValueFlipping", false),
      enable_ltr_rtl_comments: b(o, "enableLTRRTLComments", false),
      enable_media_query_order: b(o, "enableMediaQueryOrder", true),
      enable_minified_keys: b(o, "enableMinifiedKeys", true),
    };
    Opts {
      filename: o.get("filename").and_then(J::as_str).map(String::from),
      syntax_hint: o.get("__syntaxHint").and_then(J::as_str).map(String::from),
      host_parsed: false,
      import_sources: import_sources(o),
      runtime_injection: runtime_injection(o),
      dev_class_names: b(o, "enableDevClassNames", dev),
      debug_data_prop,
      inlined_conditional_merge: b(o, "enableInlinedConditionalMerge", true),
      module_resolution,
      env,
      treeshake_compensation: b(o, "treeshakeCompensation", false),
      sx_prop_name: match o.get("sxPropName") {
        Some(J::Bool(false)) => None,
        Some(J::String(s)) => Some(s.clone()),
        _ => Some("sx".into()),
      },
      css,
      resolver_fn: o
        .get("unstable_moduleResolution")
        .and_then(|m| m.get("filePathResolver"))
        .and_then(crate::value::js_fn_id),
      canonical_fn: o
        .get("unstable_moduleResolution")
        .and_then(|m| m.get("getCanonicalFilePath"))
        .and_then(crate::value::js_fn_id),
      debug_file_path_fn: o.get("debugFilePath").and_then(crate::value::js_fn_id),
      rewrite_aliases: b(o, "rewriteAliases", false),
      source_maps: match o.get("sourceMaps") {
        Some(J::Bool(v)) => *v,
        Some(J::String(s)) => s == "inline" || s == "both",
        _ => o
          .get("inputSourceMap")
          .is_some_and(|v| !v.is_null() && *v != J::Bool(false)),
      },
      line_map: None,
      input_source_map: o
        .get("inputSourceMap")
        .filter(|v| !v.is_null() && *v != &J::Bool(false))
        .cloned(),
      aliases: aliases(o),
      flow: crate::parse::FlowOptions::from_json(o),
      edits: b(o, "edits", false),
      script: b(o, "script", false),
    }
  }
}
