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
use crate::shared::{ImportSource, RuntimeInjectionOption, StyleXTransformOptions};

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

/// The most option data, in estimated bytes, one entry keeps. An entry holds
/// the options twice (the key and the normalized copy), so its cost is twice
/// its options' size. Larger options are prepared for each call, as before
/// the cache.
pub(super) const CACHED_ENTRY_BYTES: usize = 1 << 20;

/// The most option data, in estimated bytes, each thread's cache keeps.
pub(super) const CACHED_BYTES: usize = 4 << 20;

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

struct Entry {
    key: StyleXTransformOptions,
    prepared: Rc<Prepared>,
    /// The entry's estimated cost ([`CACHED_ENTRY_BYTES`]).
    bytes: usize,
}

thread_local! {
    static CACHE: RefCell<Vec<Entry>> = const { RefCell::new(Vec::new()) };
}

/// The estimated bytes this thread's cache keeps.
#[cfg(test)]
fn cache_bytes() -> usize {
    CACHE.with(|cache| cache.borrow().iter().map(|entry| entry.bytes).sum())
}

/// The deepest option data the cache keeps. Comparing, copying and freeing an
/// entry recurse once per level, on whatever thread the caller runs.
pub(super) const CACHED_DEPTH: usize = 64;

/// The prepared form of `options`, from this thread's cache when an earlier
/// call had the same options. `None` when the options nest deeper than
/// [`CACHED_DEPTH`] or hold more than [`CACHED_ENTRY_BYTES`]: the caller
/// prepares them on the large stack ([`prepare`]) and keeps nothing.
pub(super) fn cached(options: &StyleXTransformOptions) -> Option<Rc<Prepared>> {
    // Comparing with a key recurses no deeper than the key.
    let hit = CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        let at = cache
            .iter()
            .position(|entry| same_options(&entry.key, options))?;
        let entry = cache.remove(at);
        let prepared = Rc::clone(&entry.prepared);
        cache.insert(0, entry);
        Some(prepared)
    });
    if hit.is_some() {
        return hit;
    }
    let bytes = option_bytes(options, CACHED_DEPTH, CACHED_ENTRY_BYTES)?;
    let mut key = options.clone();
    for name in PER_FILE {
        key.additional_options.shift_remove(name);
    }
    let prepared = Rc::new(prepare(&key));
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        cache.insert(
            0,
            Entry {
                key,
                prepared: Rc::clone(&prepared),
                bytes,
            },
        );
        cache.truncate(CACHED);
        let mut total = 0;
        let keep = cache
            .iter()
            .take_while(|entry| {
                total += entry.bytes;
                total <= CACHED_BYTES
            })
            .count();
        cache.truncate(keep.max(1));
    });
    Some(prepared)
}

/// The estimated bytes an entry for `options` keeps (strings, keys and a
/// fixed cost per value, for each copy), or `None` when a value nests deeper
/// than `depth_limit` or the estimate is larger than `byte_limit`. The key
/// and the normalized options each copy every option; the gate also keeps
/// the import sources and the runtime injection path as needles. Walks
/// without recursing.
fn option_bytes(
    options: &StyleXTransformOptions,
    depth_limit: usize,
    byte_limit: usize,
) -> Option<usize> {
    const VALUE: usize = 32;
    let names = |from: &str, alias: &str| from.len() + alias.len() + 2 * VALUE;
    let mut typed = options
        .import_sources
        .iter()
        .map(|source| match source {
            ImportSource::Named(name) => name.len() + VALUE,
            ImportSource::Aliased { from, as_ } => names(from, as_),
        })
        .sum::<usize>();
    typed += match &options.runtime_injection {
        RuntimeInjectionOption::Bool(_) => VALUE,
        RuntimeInjectionOption::Path(path) => path.len() + VALUE,
        RuntimeInjectionOption::Named { from, as_ } => names(from, as_),
    };
    // Additional options are kept twice, typed ones three times.
    let byte_limit = byte_limit.checked_sub(3 * typed)? / 2;
    let mut bytes = 0usize;
    let mut pending: Vec<(&Value, usize)> = Vec::new();
    for (name, value) in &options.additional_options {
        bytes += name.len() + VALUE;
        pending.push((value, 1));
    }
    while let Some((value, depth)) = pending.pop() {
        if depth > depth_limit {
            return None;
        }
        bytes += VALUE;
        match value {
            Value::String(text) => bytes += text.len(),
            Value::Array(items) => pending.extend(items.iter().map(|item| (item, depth + 1))),
            Value::Object(entries) => {
                for (name, item) in entries {
                    bytes += name.len() + VALUE;
                    pending.push((item, depth + 1));
                }
            }
            _ => {}
        }
        if bytes > byte_limit {
            return None;
        }
    }
    Some(2 * bytes + 3 * typed)
}

/// Prepares `options` (the [`PER_FILE`] keys, if present, are not read).
pub(super) fn prepare(options: &StyleXTransformOptions) -> Prepared {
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

    fn get(options: &StyleXTransformOptions) -> Rc<Prepared> {
        cached(options).expect("shallow options are cached")
    }

    #[test]
    fn deep_option_data_is_not_cached() {
        let mut deep = Value::Null;
        // The value inside the outermost array is one level deeper.
        for _ in 1..CACHED_DEPTH {
            deep = Value::Array(vec![deep]);
        }
        let mut options = StyleXTransformOptions::default();
        options
            .additional_options
            .insert("unused".into(), deep.clone());
        assert!(cached(&options).is_some());
        options
            .additional_options
            .insert("unused".into(), Value::Array(vec![deep]));
        assert!(cached(&options).is_none());
    }

    #[test]
    fn large_option_data_is_bounded_by_bytes() {
        // Review: eight distinct 8 MiB payloads were all kept, twice each.
        let with = |len: usize, tag: char| {
            let mut options = StyleXTransformOptions::default();
            options.additional_options.insert(
                "ignoredOptionData".into(),
                Value::String(std::iter::repeat_n(tag, len).collect()),
            );
            options
        };
        assert!(cached(&with(CACHED_ENTRY_BYTES, 'a')).is_none());
        // Typed options count too.
        let sources = StyleXTransformOptions {
            import_sources: vec![ImportSource::Named("s".repeat(CACHED_ENTRY_BYTES))],
            ..Default::default()
        };
        assert!(cached(&sources).is_none());
        let injection = StyleXTransformOptions {
            runtime_injection: RuntimeInjectionOption::Path("r".repeat(CACHED_ENTRY_BYTES / 2)),
            ..Default::default()
        };
        assert!(cached(&injection).is_none());
        for tag in ['b', 'c', 'd', 'e', 'f', 'g', 'h', 'i'] {
            assert!(cached(&with(CACHED_ENTRY_BYTES / 4, tag)).is_some());
            assert!(cache_bytes() <= CACHED_BYTES, "{}", cache_bytes());
        }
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
        assert!(Rc::ptr_eq(&get(&a), &get(&b)));
        assert!(!Rc::ptr_eq(&get(&a), &get(&c)));
        assert!(!get(&a)
            .options
            .additional_options
            .contains_key("__sourceFileName"));
        // Reordered entries prepare again; the result is the same.
        let (pd, pe) = (get(&d), get(&e));
        assert!(!Rc::ptr_eq(&pd, &pe));
        assert_eq!(pd.errors, pe.errors);
        // `env` objects share an entry whatever they hold; other `env` values do not.
        let f = options(serde_json::json!({"env": {"__stylexHandle": 1}}));
        let g = options(serde_json::json!({"env": {"__stylexHandle": 2}}));
        let h = options(serde_json::json!({"env": 3}));
        assert!(Rc::ptr_eq(&get(&f), &get(&g)));
        assert!(!Rc::ptr_eq(&get(&f), &get(&h)));
        assert_eq!(get(&h).errors.len(), 1);
    }

    #[test]
    fn option_errors_are_kept_with_the_entry() {
        let bad = options(serde_json::json!({"dev": 3, "__sourceFileName": "a.js"}));
        let first = get(&bad).errors.clone();
        assert_eq!(first.len(), 1, "{first:?}");
        let again = options(serde_json::json!({"dev": 3, "__sourceFileName": "b.js"}));
        assert_eq!(get(&again).errors, first);
    }
}
