//! Thin bridge to the typed source-preserving frontend.
use anyhow::Result;
use swc_core::ecma::ast::Module;

use crate::utils::parser::ParsedModule;

#[path = "../source_edits.rs"]
pub(crate) mod source_edits;
pub(super) use source_edits::{EmitOptions, SourcePreservingOutput, Verify};

/// Output for a module the core cannot change; the caller must prove that.
pub(super) fn emit_verbatim(
    file: &swc_core::common::SourceFile,
    with_map: bool,
) -> Result<SourcePreservingOutput> {
    if with_map {
        source_edits::apply_source_edits(file, Vec::new())
    } else {
        Ok(SourcePreservingOutput {
            code: file.src.to_string(),
            edits: Vec::new(),
            map: serde_json::Value::Null,
        })
    }
}

/// `original` is cloned after the resolver and before StyleXTransform.
#[cfg_attr(not(all(test, feature = "frontend-swc")), allow(dead_code))]
pub(super) fn emit_module_with_origins(
    parsed: &ParsedModule,
    original: &Module,
) -> Result<SourcePreservingOutput> {
    emit_module_with_options(parsed, original, EmitOptions::default())
}

pub(super) fn emit_module_with_options(
    parsed: &ParsedModule,
    original: &Module,
    options: EmitOptions<'_>,
) -> Result<SourcePreservingOutput> {
    // A Flow `match` from the oxc front end is a `%match` call standing for
    // authored text the emitter can copy only once. A transform that copies
    // one (a dynamic style's value) would print the call.
    if parsed.file.src.contains("match") && flow_matches(&parsed.module) > flow_matches(original) {
        return Err(anyhow::anyhow!(
            "a Flow `match` the compiler would copy is not supported by the oxc front end"
        ));
    }
    let emit = || {
        source_edits::emit_source_preserving_with_options(
            &parsed.file,
            original,
            &parsed.module,
            &parsed.comments,
            crate::utils::parser::parser_modes::ParseOptions {
                syntax: parsed.syntax,
                source_type: parsed.source_type,
            },
            options,
        )
    };
    // A file the SWC parser read for the oxc front end has SWC's IR, so the
    // output is reparsed and compared as with SWC.
    if parsed.swc_fallback {
        crate::utils::frontend::with_front_end(crate::utils::frontend::FrontEnd::Swc, emit)
    } else {
        emit()
    }
}

/// Maps parser coordinates through the intermediate text before upstream lookup.
pub(super) fn compose_input_source_map(
    mut output: SourcePreservingOutput,
    input: Option<&serde_json::Value>,
) -> Result<SourcePreservingOutput> {
    if let Some(input) = input {
        output.map = source_edits::source_maps::compose_source_maps_with_options(
            &output.map,
            Some(input),
            source_edits::source_maps::ComposeOptions {
                intermediate_positions:
                    source_edits::source_maps::IntermediatePositions::JavaScript,
                generated_source: Some(&output.code),
            },
        )?;
    }
    Ok(output)
}

#[cfg(all(test, feature = "frontend-swc"))]
#[path = "render_tests.rs"]
mod tests;

/// The Flow `match` calls (`%match`, unbound) the oxc front end put in `module`.
fn flow_matches(module: &Module) -> usize {
    use swc_core::ecma::visit::{Visit, VisitWith};
    struct Count(usize);
    impl Visit for Count {
        fn visit_ident(&mut self, ident: &swc_core::ecma::ast::Ident) {
            if &*ident.sym == "%match" {
                self.0 += 1;
            }
        }
    }
    let mut count = Count(0);
    module.visit_with(&mut count);
    count.0
}
