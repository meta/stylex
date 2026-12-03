//! Regressions from the opt-e review: skipping the walks around StyleX sites
//! must keep every real call, and the package lookups a transform keeps must
//! not outlive a host callback that can change the filesystem.

use serde_json::json;
use std::{cell::Cell, path::PathBuf, rc::Rc};
use stylex_swc_plugin::{
    transform_source, transform_source_with_resolver, ImportResolver, StyleXTransformOptions,
};

/// A source over the size where sites are looked up, with `body` after the import.
fn padded(body: &str) -> String {
    format!(
        "/*{}*/\nimport * as stylex from '@stylexjs/stylex';\n{body}\n",
        "p".repeat(1100)
    )
}

fn options() -> StyleXTransformOptions {
    serde_json::from_value(json!({"runtimeInjection": false})).unwrap()
}

/// What the transform answers, with `separator` written as a space so outputs compare.
fn outcome(source: &str, separator: char) -> Result<(String, String, Vec<String>), String> {
    transform_source(source, "/review/sites.js", &options())
        .map(|output| {
            (
                output.code.replace(separator, " "),
                serde_json::to_string(&output.metadata_stylex).unwrap(),
                output.errors,
            )
        })
        .map_err(|error| format!("{error:#}"))
}

/// JavaScript whitespace outside ASCII next to a StyleX binding: the call is
/// compiled (or refused) exactly as with a space there.
#[test]
fn a_binding_next_to_unicode_whitespace_is_a_site() {
    for separator in [
        '\u{a0}', '\u{1680}', '\u{2003}', '\u{2028}', '\u{202f}', '\u{3000}', '\u{feff}',
    ] {
        for body in [
            "export const s={sep}stylex.create({a:{color:'red'}});",
            "export const s=stylex{sep}.create({a:{color:'red'}});",
            "const s=stylex.create({a:{color:'red'}});\nexport const p={sep}stylex.props(s.a);",
            "export const s={sep}stylex.create(123);",
        ] {
            let unicode = padded(&body.replace("{sep}", &separator.to_string()));
            let ascii = padded(&body.replace("{sep}", " "));
            assert_eq!(
                outcome(&unicode, separator),
                outcome(&ascii, ' '),
                "U+{:04X} in {body}",
                separator as u32
            );
        }
    }
}

#[derive(Debug)]
struct WritesInnerPackage {
    root: PathBuf,
    calls: Cell<u32>,
}

impl ImportResolver for WritesInnerPackage {
    fn resolve_theme_import(&self, _import: &str, _source: &str) -> Result<Option<String>, String> {
        Ok(None)
    }

    fn canonical_file_path(&self, _path: &str) -> Result<Option<String>, String> {
        let calls = self.calls.get() + 1;
        self.calls.set(calls);
        if calls == 2 {
            std::fs::write(
                self.root.join("src/lib/package.json"),
                r#"{"name":"inner"}"#,
            )
            .unwrap();
        }
        Ok(None)
    }
}

/// A host resolver that writes a nearer package.json between two theme
/// imports: the second import is named from the new package.
#[test]
fn a_package_written_by_a_host_callback_is_seen_by_the_next_lookup() {
    let root = std::env::temp_dir().join(format!("stylex-callback-package-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("src/lib")).unwrap();
    std::fs::write(root.join("package.json"), r#"{"name":"outer"}"#).unwrap();
    for file in ["a.stylex.js", "b.stylex.js"] {
        std::fs::write(root.join("src/lib").join(file), "").unwrap();
    }
    let source = "import * as stylex from '@stylexjs/stylex';\nimport {tokens as a} from './lib/a.stylex';\nimport {tokens as b} from './lib/b.stylex';\nexport const s=stylex.create({root:{color:a.color,backgroundColor:b.color}});";
    let options: StyleXTransformOptions = serde_json::from_value(json!({
        "runtimeInjection": false,
        "unstable_moduleResolution": {"type": "commonJS", "rootDir": root.to_str().unwrap()},
    }))
    .unwrap();
    let resolver = Rc::new(WritesInnerPackage {
        root: root.clone(),
        calls: Cell::new(0),
    });
    let output = transform_source_with_resolver(
        source,
        root.join("src/app.js").to_str().unwrap(),
        &options,
        resolver,
    )
    .unwrap();
    let _ = std::fs::remove_dir_all(&root);
    let rules: Vec<&str> = output
        .metadata_stylex
        .iter()
        .map(|rule| rule.1.ltr.as_str())
        .collect();
    // `b.stylex.js` is named `inner:b.stylex.js`, as the package written before its lookup says.
    assert!(
        rules.contains(&".x7h27jb{background-color:var(--xl6a60t)}"),
        "{rules:?}"
    );
}
