//! Front-end printing for `emit_owned_node`, and the opt-in print capture.
//!
//! - With the oxc front end selected (and the `frontend-oxc` feature), generated
//!   nodes print through `stylex_frontend_oxc::print`. A node kind or shape that
//!   printer does not support falls back to SWC's codegen and is counted
//!   (`print_fallbacks`).
//! - `STYLEX_CAPTURE_PRINT=/path/file.jsonl` appends one JSON line per printed
//!   node: `{"kind", "node", "code"}`, where `node` is the IR after
//!   `GeneratedStrings` (serde of `swc_ecma_ast`) and `code` is SWC's output.
//!   The variable is read once; when unset, the cost is one atomic load.

use std::any::Any;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use serde::Serialize;

static PRINT_FALLBACKS: AtomicUsize = AtomicUsize::new(0);

/// How many generated nodes the oxc printer did not support so far (they
/// printed through SWC's codegen instead).
#[allow(dead_code)]
pub fn print_fallbacks() -> usize {
    PRINT_FALLBACKS.load(Ordering::Relaxed)
}

/// Prints `node` with the oxc front end's printer, if it is selected and the
/// node kind is one it prints. `None` means: print with SWC.
#[cfg(feature = "frontend-oxc")]
#[cfg_attr(not(feature = "frontend-swc"), allow(dead_code))]
pub(super) fn print_with_front_end(node: &dyn Any) -> Option<String> {
    use stylex_frontend_oxc::print;
    use swc_core::ecma::ast::{Expr, ModuleItem, Stmt};
    if crate::utils::frontend::current() != crate::utils::frontend::FrontEnd::Oxc {
        return None;
    }
    let printed = if let Some(expr) = node.downcast_ref::<Expr>() {
        print::print_expr(expr)
    } else if let Some(stmt) = node.downcast_ref::<Stmt>() {
        print::print_stmt(stmt)
    } else if let Some(item) = node.downcast_ref::<ModuleItem>() {
        print::print_module_item(item)
    } else {
        print::print_any(node)
    };
    match printed {
        Ok(code) => Some(code),
        Err(_) => {
            PRINT_FALLBACKS.fetch_add(1, Ordering::Relaxed);
            None
        }
    }
}

#[cfg(not(feature = "frontend-oxc"))]
pub(super) fn print_with_front_end(_node: &dyn Any) -> Option<String> {
    None
}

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
