//! The opt-in print capture for `emit_owned_node`.
//!
//! - `STYLEX_CAPTURE_PRINT=/path/file.jsonl` appends one JSON line per printed
//!   node: `{"kind", "node", "code"}`, where `node` is the IR after
//!   `GeneratedStrings` (serde of `swc_ecma_ast`) and `code` is SWC's output.
//!   The variable is read once; when unset, the cost is one atomic load.

use std::sync::{Mutex, OnceLock};

use serde::Serialize;

fn capture_file() -> Option<&'static Mutex<std::fs::File>> {
    static FILE: OnceLock<Option<Mutex<std::fs::File>>> = OnceLock::new();
    FILE.get_or_init(|| {
        let path = std::env::var_os("STYLEX_CAPTURE_PRINT")?;
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .ok()
            .map(Mutex::new)
    })
    .as_ref()
}

/// Appends `node` and SWC's `code` for it to the capture file, if one is set.
pub(super) fn capture<N: Serialize>(node: &N, code: &str) {
    let Some(file) = capture_file() else {
        return;
    };
    let kind = std::any::type_name::<N>().rsplit("::").next().unwrap_or("");
    let Ok(node) = serde_json::to_value(node) else {
        return;
    };
    let mut line = serde_json::json!({ "kind": kind, "node": node, "code": code }).to_string();
    line.push('\n');
    if let Ok(mut file) = file.lock() {
        use std::io::Write;
        let _ = file.write_all(line.as_bytes());
    }
}
