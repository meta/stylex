//! Test hook: `STYLEX_CAPTURE_FRAMES=/path/file.jsonl` appends one JSON line
//! per code frame `stylex-diagnostics` locates (`{file, source, span, line,
//! target, declaration?, message?, rendered?}`, `target` the fault expression
//! as IR JSON, `declaration` the binding framed instead),
//! for comparing the oxc code-frame port with it
//! (`stylex_frontend_oxc`'s `examples/frame_check.rs`).

use std::sync::{Mutex, OnceLock};

use stylex_diagnostics::code_frame::{install_frame_capture, FrameCapture};

fn output() -> Option<&'static Mutex<std::fs::File>> {
    static FILE: OnceLock<Option<Mutex<std::fs::File>>> = OnceLock::new();
    FILE.get_or_init(|| {
        let path = std::env::var_os("STYLEX_CAPTURE_FRAMES")?;
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .ok()
            .map(Mutex::new)
    })
    .as_ref()
}

fn capture(frame: &FrameCapture<'_>) {
    let Some(out) = output() else {
        return;
    };
    let Ok(target) = serde_json::to_value(frame.target) else {
        return;
    };
    let mut line = serde_json::json!({
        "file": frame.file_name,
        "source": frame.source,
        "span": frame.span,
        "line": frame.line,
        "target": target,
        "declaration": frame.declaration,
        "message": frame.message,
        "rendered": frame.rendered,
    })
    .to_string();
    line.push('\n');
    if let Ok(mut file) = out.lock() {
        use std::io::Write;
        let _ = file.write_all(line.as_bytes());
    }
}

/// Installs the hook when the variable is set (once per process).
pub(crate) fn install_from_env() {
    if output().is_some() {
        install_frame_capture(capture);
    }
}
