//! Test hook: a shadow run of the oxc splice emitter
//! (`stylex_frontend_oxc::emit`) on the changes this emitter makes, when
//! `STYLEX_SHADOW_OXC_EMIT=/path/file.jsonl` is set. Each guided emission
//! (every changed item explained by the transform's log, no general
//! planning) is replayed as oxc edits: the rewrites `guided_root` planned,
//! the items `list` inserted and removed. One JSON line per emission:
//! `{"file", "status", "detail"}` with status `same` (code and map bytes
//! equal), `differ`, `not-raised`, `failed`, `unguided` or `no-log`.
//! Unset, the hook costs one atomic load per emission.

use super::*;
use std::cell::RefCell;
use std::sync::{Mutex, OnceLock};

pub(super) enum Planned<'a> {
    Expr(Span, &'a Expr),
    Opening(Span, &'a JSXOpeningElement),
}

#[cfg(feature = "frontend-oxc")]
struct Log {
    ops: stylex_frontend_oxc::shadow::ShadowOps,
    valid: bool,
    guided: bool,
}

#[cfg(feature = "frontend-oxc")]
thread_local! {
    static LOG: RefCell<Option<Log>> = const { RefCell::new(None) };
}

fn output_file() -> Option<&'static Mutex<std::fs::File>> {
    static FILE: OnceLock<Option<Mutex<std::fs::File>>> = OnceLock::new();
    FILE.get_or_init(|| {
        let path = std::env::var_os("STYLEX_SHADOW_OXC_EMIT")?;
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .ok()
            .map(Mutex::new)
    })
    .as_ref()
}

#[cfg(feature = "frontend-oxc")]
fn offset(file: &SourceFile, span: Span) -> (u32, u32) {
    (span.lo.0 - file.start_pos.0, span.hi.0 - file.start_pos.0)
}

#[allow(unused_variables)]
pub(super) fn start(guided: bool, file: &SourceFile, original: &Module) {
    #[cfg(feature = "frontend-oxc")]
    if output_file().is_some() {
        struct Contexts<'f>(&'f SourceFile, Vec<(u32, u32)>);
        impl Visit for Contexts<'_> {
            fn visit_ident(&mut self, ident: &Ident) {
                if !ident.span.is_dummy() && ident.span.lo >= self.0.start_pos {
                    self.1
                        .push((ident.span.lo.0 - self.0.start_pos.0, ident.ctxt.as_u32()));
                }
            }
        }
        let mut contexts = Contexts(file, Vec::new());
        original.visit_with(&mut contexts);
        LOG.with(|log| {
            *log.borrow_mut() = Some(Log {
                ops: stylex_frontend_oxc::shadow::ShadowOps {
                    contexts: contexts.1,
                    ..Default::default()
                },
                valid: true,
                guided,
            })
        });
    }
}

pub(super) fn invalidate() {
    #[cfg(feature = "frontend-oxc")]
    LOG.with(|log| {
        if let Some(log) = log.borrow_mut().as_mut() {
            log.valid = false;
        }
    });
}

#[allow(unused_variables)]
pub(super) fn rewrite(file: &SourceFile, planned: Planned<'_>) {
    #[cfg(feature = "frontend-oxc")]
    LOG.with(|log| {
        use stylex_frontend_oxc::shadow::ShadowRewrite;
        if let Some(log) = log.borrow_mut().as_mut() {
            if !source_range(
                file,
                match &planned {
                    Planned::Expr(span, _) | Planned::Opening(span, _) => *span,
                },
            )
            .is_ok()
            {
                log.valid = false;
                return;
            }
            log.ops.rewrites.push(match planned {
                Planned::Expr(span, new) => ShadowRewrite::Expr {
                    old: offset(file, span),
                    new: new.clone(),
                },
                Planned::Opening(span, new) => ShadowRewrite::Opening {
                    old: offset(file, span),
                    new: new.clone(),
                },
            });
        }
    });
}

#[allow(unused_variables)]
pub(super) fn remove(file: &SourceFile, span: Span) {
    #[cfg(feature = "frontend-oxc")]
    LOG.with(|log| {
        if let Some(log) = log.borrow_mut().as_mut() {
            log.ops.removes.push(offset(file, span));
        }
    });
}

#[allow(unused_variables)]
pub(super) fn insert(position: usize, items: &[Root<'_>]) {
    #[cfg(feature = "frontend-oxc")]
    LOG.with(|log| {
        if let Some(log) = log.borrow_mut().as_mut() {
            log.ops.inserts.push((
                position as u32,
                items
                    .iter()
                    .map(|item| match item {
                        Root::Module(item) => (*item).clone(),
                        Root::Statement(stmt) => ModuleItem::Stmt((*stmt).clone()),
                    })
                    .collect(),
            ));
        }
    });
}

#[allow(unused_variables)]
pub(super) fn finish(
    file: &SourceFile,
    grammar: ParseOptions,
    source_map: bool,
    unguided: bool,
    output: &Result<SourcePreservingOutput>,
) {
    #[cfg(feature = "frontend-oxc")]
    {
        let Some(log) = LOG.with(|log| log.borrow_mut().take()) else {
            return;
        };
        let Some(out) = output_file() else {
            return;
        };
        let Ok(output) = output else {
            return;
        };
        use stylex_frontend_oxc::shadow::{shadow_emit, ShadowOutcome};
        let (status, detail) = if !log.guided {
            ("no-log", String::new())
        } else if !log.valid || unguided {
            ("unguided", String::new())
        } else {
            match shadow_emit(
                &file.src,
                &file.name.to_string(),
                crate::utils::frontend::dialect(grammar.syntax),
                crate::utils::frontend::source_type(grammar.source_type),
                file.start_pos.0,
                &log.ops,
                source_map,
            ) {
                ShadowOutcome::Emitted { code, map_json } => {
                    let today_map = (!output.map.is_null()).then(|| output.map.to_string());
                    if code == output.code && map_json == today_map {
                        ("same", String::new())
                    } else if code == output.code {
                        ("differ", "map".to_owned())
                    } else {
                        (
                            "differ",
                            format!("today: {:?}\noxc:   {:?}", output.code, code),
                        )
                    }
                }
                ShadowOutcome::NotRaised(what) => ("not-raised", what),
                ShadowOutcome::Failed(error) => ("failed", error),
            }
        };
        let mut line = serde_json::json!({
            "file": file.name.to_string(),
            "status": status,
            "detail": detail,
            "rewrites": log.ops.rewrites.len(),
            "inserts": log.ops.inserts.len(),
            "removes": log.ops.removes.len(),
        })
        .to_string();
        line.push('\n');
        if let Ok(mut file) = out.lock() {
            use std::io::Write;
            let _ = file.write_all(line.as_bytes());
        }
    }
}
