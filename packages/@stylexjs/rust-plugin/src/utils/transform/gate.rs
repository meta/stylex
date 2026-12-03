//! The pre-parse gate: a substring scan of the source text that proves a file
//! cannot hold anything the compiler acts on, so it is returned unchanged
//! without being parsed. The idea comes from oj_stylex's `gate.rs` (MIT,
//! Lovable Labs; see crates/NOTICE.md); the needles and the escape rule here
//! follow this compiler's own no-change proof (`fast_path`).
//!
//! `fast_path::may_transform` looks at the values of string literals,
//! template elements and identifier names. A value equals its source text
//! unless the text holds an escape (`\` in strings, templates and
//! identifiers) or a character reference (`&` in JSX attribute strings). So a
//! file passes the gate only if no needle occurs in its text and no escape or
//! reference in it could produce a needle character.
use memchr::memmem::Finder;

use crate::shared::{ImportSource, RuntimeInjectionOption, StyleXTransformOptions};

/// Every built-in import source, the atoms source, the default runtime
/// injection path and the theme-file suffix contain it.
const STYLEX: &str = "stylex";

pub(super) struct Gate {
    /// No needle could be built safely: every file is parsed.
    disabled: bool,
    needles: Vec<Finder<'static>>,
    /// Bytes that, after a `\`, may stand for a needle character or split
    /// the text: `x`, `u`, digits, line terminators and the needles' own
    /// bytes (any of those can be escaped to itself).
    after_backslash: [bool; 256],
}

impl Gate {
    /// The gate for normalized `options`.
    pub(super) fn new(options: &StyleXTransformOptions) -> Self {
        let mut texts: Vec<String> = vec![STYLEX.to_owned()];
        for source in &options.import_sources {
            let name = match source {
                ImportSource::Named(name) => name,
                ImportSource::Aliased { from, .. } => from,
            };
            texts.push(name.clone());
        }
        match options.additional_options.get("sxPropName") {
            Some(serde_json::Value::Bool(false)) => {}
            Some(serde_json::Value::String(name)) => texts.push(name.clone()),
            _ => texts.push("sx".to_owned()),
        }
        if let RuntimeInjectionOption::Path(path)
        | RuntimeInjectionOption::Named { from: path, .. } = &options.runtime_injection
        {
            texts.push(path.clone());
        }
        // A needle a value can hold only through text the scan cannot see
        // as such (an empty one; control characters, which `\t`, `\b`, `\f`,
        // `\v` and line continuations spell; line separators; escapes;
        // references) leaves every file to the parser.
        let disabled = texts.iter().any(|text| {
            text.is_empty()
                || text
                    .chars()
                    .any(|c| c.is_control() || matches!(c, '\\' | '&' | '\u{2028}' | '\u{2029}'))
        });
        let mut after_backslash = [false; 256];
        for byte in b"xu0123456789\r\n".iter().copied().chain([0xE2]) {
            after_backslash[byte as usize] = true;
        }
        for text in &texts {
            for byte in text.bytes() {
                // `\b`, `\f`, `\n`, `\r`, `\t` and `\v` stand for control
                // characters, not for the letter.
                if !matches!(byte, b'b' | b'f' | b'n' | b'r' | b't' | b'v') {
                    after_backslash[byte as usize] = true;
                }
            }
        }
        // A needle that contains another can only occur where that one does.
        texts.sort_by_key(String::len);
        let mut kept: Vec<String> = Vec::new();
        for text in texts {
            if !kept.iter().any(|shorter| text.contains(shorter.as_str())) {
                kept.push(text);
            }
        }
        Self {
            disabled,
            needles: kept
                .iter()
                .map(|text| Finder::new(text.as_bytes()).into_owned())
                .collect(),
            after_backslash,
        }
    }

    /// Whether the compiler may act on `source`; `false` proves it cannot.
    pub(super) fn may_match(&self, source: &str) -> bool {
        if self.disabled {
            return true;
        }
        let bytes = source.as_bytes();
        if self
            .needles
            .iter()
            .any(|needle| needle.find(bytes).is_some())
        {
            return true;
        }
        let escape = memchr::memchr_iter(b'\\', bytes).any(|at| {
            bytes
                .get(at + 1)
                .is_some_and(|&next| self.after_backslash[next as usize])
        });
        // A character reference (`&amp;`, `&#64;`) in a JSX attribute string.
        escape
            || memchr::memchr_iter(b'&', bytes).any(|at| {
                bytes
                    .get(at + 1)
                    .is_some_and(|next| *next == b'#' || next.is_ascii_alphabetic())
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options(json: serde_json::Value) -> StyleXTransformOptions {
        serde_json::from_value(json).unwrap()
    }

    #[test]
    fn needles_escapes_and_references_send_a_file_to_the_parser() {
        let gate = Gate::new(&options(serde_json::json!({})));
        for (source, may) in [
            ("", false),
            ("const a = 1;", false),
            (
                "import React from 'react';\nconst re = /\\d+\\.\\w/;",
                false,
            ),
            ("const s = 'a\\nb\\t';", false),
            ("const x = a && b & c;", false),
            ("import * as stylex from '@stylexjs/stylex';", true),
            ("import x from 'stylex';", true),
            ("const v = <div sx={a} />;", true),
            ("import x from '\\x40stylexjs/stylex';", true),
            ("import x from '\\u0040stylexjs/stylex';", true),
            ("import x from '@\\stylexjs/stylex';", true),
            ("import x from '@stylexjs/st\\\nylex';", true),
            ("import x from '\\100stylexjs/stylex';", true),
            ("const s\\u0078 = 1;", true),
            ("const v = <div a=\"&#64;\" />;", true),
            ("const v = <div a=\"&amp;\" />;", true),
            ("const re = /\\s/;", true),
        ] {
            assert_eq!(gate.may_match(source), may, "{source}");
        }
    }

    #[test]
    fn option_needles_follow_the_options() {
        let gate = Gate::new(&options(serde_json::json!({
            "importSources": ["@acme/css", {"from": "react-strict-dom", "as": "css"}],
            "sxPropName": false,
            "runtimeInjection": "@acme/inject",
        })));
        assert!(gate.may_match("import {css} from '@acme/css';"));
        assert!(gate.may_match("import {css} from 'react-strict-dom';"));
        assert!(gate.may_match("import '@acme/inject';"));
        assert!(!gate.may_match("const v = <div sx={a} />;"));
        // `\a` can stand for the `a` in `@acme/css`.
        assert!(gate.may_match("const s = '\\a';"));
        let gate = Gate::new(&options(serde_json::json!({ "sxPropName": "" })));
        assert!(gate.may_match("const a = 1;"));
        // `\t` in the text spells the tab the needle holds.
        for control in ["\t", "\u{8}", "\u{b}", "\u{c}", "\u{0}"] {
            let gate = Gate::new(&options(
                serde_json::json!({ "importSources": [format!("@acme/{control}css")] }),
            ));
            assert!(gate.may_match("const a = 1;"), "{control:?}");
        }
    }
}
