//! Per-options preparation, done once per options object instead of once per
//! file: validation and Babel's defaults (`options::normalize_options`), the
//! core's parameters (`core_options::core_params`) and the pre-parse gate.
//!
//! Prepared options are cached per thread, keyed by the options' content
//! without the keys that change from file to file ([`PER_FILE`]), which are
//! read from the caller's options on every call.
use std::cell::RefCell;
use std::rc::Rc;

use serde_json::Value;
use stylex_structures::stylex_options::StyleXOptionsParams;

use super::gate::Gate;
use super::options::{normalize_options, TransformState};
use super::render::Verify;
use crate::shared::StyleXTransformOptions;

/// Options set per file by the integrations (the Babel plugin passes the
/// file's name, source type and input map with every call). Normalization
/// leaves them as they are, and nothing below reads them.
const PER_FILE: [&str; 5] = [
    "__sourceFileName",
    "__sourceType",
    "__syntax",
    "inputSourceMap",
    "sourceMaps",
];

/// How many option sets each thread keeps.
const CACHED: usize = 8;

pub(super) struct Prepared {
    /// The normalized options, without the [`PER_FILE`] keys.
    pub options: StyleXTransformOptions,
    /// The option errors normalization reported (Babel's `logAndDefault`).
    pub errors: Vec<String>,
    /// The core's parameters without the host's (`env`, the host environment,
    /// the resolver and the debug file namer), or the error building them.
    pub params: Result<StyleXOptionsParams, String>,
    /// `None` when `__preParseGate: false` asks for every file to be parsed.
    pub gate: Option<Gate>,
    pub verify: Verify,
}

thread_local! {
    static CACHE: RefCell<Vec<(StyleXTransformOptions, Rc<Prepared>)>> =
        const { RefCell::new(Vec::new()) };
}

/// The prepared form of `options`, from this thread's cache when an earlier
/// call had the same options.
pub(super) fn prepared(options: &StyleXTransformOptions) -> Rc<Prepared> {
    let hit = CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        let at = cache
            .iter()
            .position(|(key, _)| same_options(key, options))?;
        let entry = cache.remove(at);
        let prepared = Rc::clone(&entry.1);
        cache.insert(0, entry);
        Some(prepared)
    });
    if let Some(prepared) = hit {
        return prepared;
    }
    let mut key = options.clone();
    for name in PER_FILE {
        key.additional_options.shift_remove(name);
    }
    let prepared = Rc::new(prepare(&key));
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        cache.insert(0, (key, Rc::clone(&prepared)));
        cache.truncate(CACHED);
    });
    prepared
}

fn prepare(options: &StyleXTransformOptions) -> Prepared {
    let mut state = TransformState { errors: Vec::new() };
    let options = normalize_options(options, &mut state);
    let params = super::core_options::core_params(&options, None, Default::default())
        .map_err(|error| error.to_string());
    Prepared {
        gate: (options.additional_options.get("__preParseGate") != Some(&Value::Bool(false)))
            .then(|| Gate::new(&options)),
        verify: super::verify_output(&options),
        options,
        errors: state.errors,
        params,
    }
}

/// Whether `key` (options without their [`PER_FILE`] keys) and `options`
/// prepare the same way: the same entries in the same order, ignoring the
/// [`PER_FILE`] keys of `options`.
fn same_options(key: &StyleXTransformOptions, options: &StyleXTransformOptions) -> bool {
    if key.import_sources != options.import_sources
        || key.rewrite_aliases != options.rewrite_aliases
        || key.runtime_injection != options.runtime_injection
    {
        return false;
    }
    let mut theirs = options
        .additional_options
        .iter()
        .filter(|(name, _)| !PER_FILE.contains(&name.as_str()));
    for (name, value) in &key.additional_options {
        match theirs.next() {
            Some((other_name, other))
                if other_name == name
                    && (same_value(value, other) || (name == "env" && same_kind(value, other))) => {
            }
            _ => return false,
        }
    }
    theirs.next().is_none()
}

/// Two `env` objects prepare the same way whatever they hold: only their
/// shape is validated, and the core takes the host's `env` values, not these
/// (the Node addon serializes a fresh handle for every call).
fn same_kind(a: &Value, b: &Value) -> bool {
    a.is_object() && b.is_object()
}

/// Equality that also requires object entries in the same order (cheaper
/// than `Value`'s, which looks each key up).
fn same_value(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && a.iter()
                    .zip(b)
                    .all(|((ka, va), (kb, vb))| ka == kb && same_value(va, vb))
        }
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same_value(a, b))
        }
        _ => a == b,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options(json: Value) -> StyleXTransformOptions {
        serde_json::from_value(json).unwrap()
    }

    #[test]
    fn per_file_keys_share_an_entry_and_other_keys_do_not() {
        let a = options(
            serde_json::json!({"dev": true, "__sourceFileName": "a.js", "sourceMaps": true}),
        );
        let b = options(serde_json::json!({"dev": true, "__sourceFileName": "b.js"}));
        let c = options(serde_json::json!({"dev": false, "__sourceFileName": "a.js"}));
        let d = options(serde_json::json!({"aliases": {"a": "x", "b": "y"}}));
        let e = options(serde_json::json!({"aliases": {"b": "y", "a": "x"}}));
        assert!(Rc::ptr_eq(&prepared(&a), &prepared(&b)));
        assert!(!Rc::ptr_eq(&prepared(&a), &prepared(&c)));
        assert!(!prepared(&a)
            .options
            .additional_options
            .contains_key("__sourceFileName"));
        // Reordered entries prepare again; the result is the same.
        let (pd, pe) = (prepared(&d), prepared(&e));
        assert!(!Rc::ptr_eq(&pd, &pe));
        assert_eq!(pd.errors, pe.errors);
        // `env` objects share an entry whatever they hold; other `env` values do not.
        let f = options(serde_json::json!({"env": {"__stylexHandle": 1}}));
        let g = options(serde_json::json!({"env": {"__stylexHandle": 2}}));
        let h = options(serde_json::json!({"env": 3}));
        assert!(Rc::ptr_eq(&prepared(&f), &prepared(&g)));
        assert!(!Rc::ptr_eq(&prepared(&f), &prepared(&h)));
        assert_eq!(prepared(&h).errors.len(), 1);
    }

    #[test]
    fn option_errors_are_kept_with_the_entry() {
        let bad = options(serde_json::json!({"dev": 3, "__sourceFileName": "a.js"}));
        let first = prepared(&bad).errors.clone();
        assert_eq!(first.len(), 1, "{first:?}");
        let again = options(serde_json::json!({"dev": 3, "__sourceFileName": "b.js"}));
        assert_eq!(prepared(&again).errors, first);
    }
}
