//! Emission: the transformed program's changes spliced into the original
//! text by the oxc front end's emitter (`stylex_frontend_oxc::emit`), the
//! output check, and source-map composition.
use anyhow::{anyhow, Result};
use std::cell::OnceCell;

use stylex_frontend_oxc::Dialect;
use stylex_oxc_ast::{
    allocator::Allocator,
    ast::Program,
    span::{GetSpan, Span},
};
use stylex_transform::EmitLog;

use crate::utils::parser::SourceType;

#[path = "../source_maps.rs"]
pub(crate) mod source_maps;

/// The emitted code and its Source Map v3 (`null` when no map was asked
/// for). Both generated and original columns are UTF-16 columns.
pub(super) struct SourcePreservingOutput {
    pub code: String,
    pub map: serde_json::Value,
}

/// When the emitter checks its output by reparsing it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verify {
    Always,
    Never,
    /// Only when some change was left to the check: an inserted item that
    /// is not a generated import or `const`, a statement boundary the guard
    /// could not decide, or a statement the transform's log does not explain
    /// (printed whole).
    Unguided,
}

pub(super) struct EmitOptions<'s> {
    /// Build the source map (otherwise `map` is `null`).
    pub source_map: bool,
    pub verify: Verify,
    pub file_name: &'s str,
    pub dialect: Dialect,
    /// The source type the parse resolved.
    pub source_type: SourceType,
}

/// Flow input read through Flow's parser, and the ranges `flow_ast::apply`
/// restored in the program.
pub(super) type FlowRestored<'f> = (
    &'f stylex_frontend_oxc::flow::FlowSource,
    Vec<std::ops::Range<u32>>,
);

/// The authored program: a copy of the parsed program (contexts and node ids
/// kept), taken before the core rewrites it in place, for the emitter's old
/// nodes and an error frame's declaration.
pub(super) struct Authored<'f, 'a> {
    text: &'a str,
    program: Program<'a>,
    flow: Option<FlowRestored<'f>>,
    /// The original ranges a reprint would lose (`FlowSource::unrestorable`).
    flow_unrestorable: OnceCell<Option<Vec<std::ops::Range<u32>>>>,
}

impl<'f, 'a> Authored<'f, 'a> {
    /// `program` as parsed, bound (`write_contexts`) and, for Flow input,
    /// with `flow_ast::apply` run (which returned `restored`).
    pub fn new(
        allocator: &'a Allocator,
        text: &'a str,
        program: &Program<'a>,
        flow: Option<FlowRestored<'f>>,
    ) -> Self {
        Self {
            text,
            program: stylex_oxc_ast::clone_keep(program, allocator),
            flow,
            flow_unrestorable: OnceCell::new(),
        }
    }

    pub fn program(&self) -> Result<&Program<'a>> {
        Ok(&self.program)
    }

    /// For Flow input read through Flow's parser, the original ranges a reprint of an
    /// authored statement would lose (`None` inside: any reprint would). `None` otherwise.
    pub fn flow_unrestorable(&self) -> Option<Option<&[std::ops::Range<u32>]>> {
        let (flow, restored) = self.flow.as_ref()?;
        let ranges = self
            .flow_unrestorable
            .get_or_init(|| Some(flow.unrestorable(self.text, restored)));
        ranges.as_ref().map(|ranges| Some(ranges.as_slice()))
    }
}

fn map_value(map: Option<stylex_frontend_oxc::emit::SourceMap>) -> Result<serde_json::Value> {
    match map {
        Some(map) => serde_json::from_str(&map.to_json())
            .map_err(|error| anyhow!("the emitter wrote an invalid source map: {error}")),
        None => Ok(serde_json::Value::Null),
    }
}

/// Output for a module the core does not change.
pub(super) fn emit_verbatim(
    source: &str,
    file_name: &str,
    with_map: bool,
) -> Result<SourcePreservingOutput> {
    if with_map {
        let output =
            stylex_frontend_oxc::emit::apply_text_edits(source, file_name, Vec::new(), true)?;
        Ok(SourcePreservingOutput {
            code: output.code,
            map: map_value(output.map)?,
        })
    } else {
        Ok(SourcePreservingOutput {
            code: source.to_owned(),
            map: serde_json::Value::Null,
        })
    }
}

/// Whether the transform changed anything: a logged rewrite, a touched node,
/// a rewritten import or a different list of top-level statements.
fn changed(
    program: &Program<'_>,
    top_level_spans: &[Span],
    log: &EmitLog,
    alias_rewrites: &[(Span, String)],
) -> bool {
    !log.is_empty()
        || !log.touched.is_empty()
        || !log.unlogged.is_empty()
        || !log.removed_statements.is_empty()
        || !alias_rewrites.is_empty()
        || program.body.len() != top_level_spans.len()
        || program
            .body
            .iter()
            .zip(top_level_spans)
            .any(|(item, span)| item.span() != *span)
}

/// Emits `program` (transformed in place from the text `source`) by splicing
/// its changes into the text.
#[allow(clippy::too_many_arguments)]
pub(super) fn emit_program<'a>(
    allocator: &'a Allocator,
    source: &str,
    program: &Program<'a>,
    top_level_spans: &[Span],
    log: &EmitLog,
    alias_rewrites: &[(Span, String)],
    authored: &Authored<'_, 'a>,
    options: EmitOptions<'_>,
) -> Result<SourcePreservingOutput> {
    if !changed(program, top_level_spans, log, alias_rewrites) {
        return emit_verbatim(source, options.file_name, options.source_map);
    }
    // A Flow `match` is a `%match` call standing for authored text the emitter can
    // keep only in place. A transform that copies one (a dynamic style's value) would
    // print the call.
    if options.dialect == Dialect::Flow && source.contains("match") && copies_flow_match(program) {
        return Err(anyhow!(
            "a Flow `match` the compiler would copy is not supported"
        ));
    }
    let original = authored.program()?;
    let planned = super::edits::build(
        allocator,
        source,
        original,
        program,
        top_level_spans,
        log,
        alias_rewrites,
        authored.flow_unrestorable(),
    )?;
    let output = stylex_frontend_oxc::emit::emit(
        allocator,
        source,
        original,
        planned.edits,
        stylex_frontend_oxc::emit::EmitOptions {
            source_map: options.source_map,
            file_name: options.file_name,
            // The blanked Flow syntax a reprinted block may copy back.
            gaps: authored.flow_unrestorable().flatten(),
        },
    )?;
    super::edits::check_flow_regenerated(authored.flow_unrestorable(), &output.regenerated)?;
    // A Flow `match` is a surrogate in the AST: printing any of it outside a
    // case body would write that surrogate over the authored syntax.
    if let Some((flow, _)) = &authored.flow {
        let facts = &flow.facts;
        // A printed part's own text, without the white space around it.
        let trimmed = |range: &std::ops::Range<usize>| {
            let text = authored.text.get(range.clone()).unwrap_or("");
            let start = range.start + (text.len() - text.trim_start().len());
            let end = range.end - (text.len() - text.trim_end().len());
            start..end.max(start)
        };
        let in_body = |range: &std::ops::Range<usize>| {
            let range = trimmed(range);
            range.is_empty()
                || facts
                    .match_bodies
                    .iter()
                    .any(|&(start, end)| start as usize <= range.start && range.end <= end as usize)
        };
        let printed = facts
            .match_expressions
            .iter()
            .chain(&facts.match_statements)
            .find(|&&(start, end)| {
                output.regenerated.iter().any(|range| {
                    (range.start as u32) < end && start < range.end as u32 && !in_body(range)
                })
            });
        if let Some(&(start, end)) = printed {
            return Err(anyhow!(
                "the compiler would have to reprint a Flow match expression ({start}..{end})"
            ));
        }
    }
    let verify = match options.verify {
        Verify::Always => true,
        Verify::Never => false,
        Verify::Unguided => output.unguided || planned.unguided,
    };
    if verify {
        let source_type = stylex_frontend_oxc::oxc_source_type(
            options.dialect,
            match options.source_type {
                SourceType::Script => stylex_frontend_oxc::SourceType::Script,
                _ => stylex_frontend_oxc::SourceType::Module,
            },
        );
        // A program the core promoted to a module is checked as one.
        let source_type = if program.source_type.is_module() {
            source_type.with_module(true)
        } else {
            source_type
        };
        if options.dialect == Dialect::Flow {
            // Flow output is read as Flow input is (through Flow's parser when it has
            // Flow syntax, with its types back as opaque types).
            let scratch = Allocator::default();
            let parsed = stylex_frontend_oxc::parse_program(
                &scratch,
                &output.code,
                options.dialect,
                if program.source_type.is_module() {
                    stylex_frontend_oxc::SourceType::Module
                } else {
                    stylex_frontend_oxc::SourceType::Script
                },
            )
            .map_err(|error| anyhow!("emitted code does not parse: {}", error.message))?;
            let mut emitted = parsed.program;
            if let Some(flow) = &parsed.flow {
                stylex_frontend_oxc::flow_ast::apply(&mut emitted, &scratch, &output.code, flow);
            }
            stylex_frontend_oxc::emit::check_output_program(&scratch, emitted, program)?;
            // The AST has one type-only kind for `type x` and `typeof x`.
            if let Some((authored_flow, _)) = &authored.flow {
                let none = stylex_frontend_oxc::flow::FlowFacts::default();
                let emitted_facts = parsed.flow.as_ref().map_or(&none, |flow| &flow.facts);
                check_specifier_kinds(
                    authored.text,
                    &authored_flow.facts,
                    &output.code,
                    emitted_facts,
                )?;
            }
        } else {
            stylex_frontend_oxc::emit::check_output(&output.code, source_type, program)?;
        }
    }
    Ok(SourcePreservingOutput {
        code: output.code,
        map: map_value(output.map)?,
    })
}

/// The output check for Flow import specifiers, which the AST marks type-only
/// alike whether written `type x` or `typeof x`: a name imported both before
/// and after the transform keeps its keyword.
fn check_specifier_kinds(
    authored: &str,
    authored_facts: &stylex_frontend_oxc::flow::FlowFacts,
    emitted: &str,
    emitted_facts: &stylex_frontend_oxc::flow::FlowFacts,
) -> Result<()> {
    // Keyed by the local name a specifier binds (unique in a module), decoded.
    fn kinds(
        text: &str,
        facts: &stylex_frontend_oxc::flow::FlowFacts,
    ) -> rustc_hash::FxHashMap<String, (bool, bool)> {
        let mut kinds = rustc_hash::FxHashMap::default();
        for specifier in &facts.type_only_specifiers {
            let rest = text.get(specifier.start as usize..).unwrap_or("");
            let end = rest.find([',', '}']).unwrap_or(rest.len());
            let Some(local) = rest[..end].split_whitespace().last() else {
                continue;
            };
            let entry = kinds
                .entry(decode_identifier(local))
                .or_insert((false, false));
            if specifier.typeof_ {
                entry.1 = true;
            } else {
                entry.0 = true;
            }
        }
        kinds
    }
    let before = kinds(authored, authored_facts);
    for (name, after) in kinds(emitted, emitted_facts) {
        if let Some(before) = before.get(&name) {
            if *before != after {
                return Err(anyhow!(
                    "emitted import specifier `{name}` changed between `type` and `typeof`"
                ));
            }
        }
    }
    Ok(())
}

/// An identifier's name with its `\\uXXXX` and `\\u{...}` escapes decoded.
fn decode_identifier(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(at) = rest.find("\\u") {
        out.push_str(&rest[..at]);
        let after = &rest[at + 2..];
        let (digits, len) = if let Some(braced) = after.strip_prefix('{') {
            let close = braced.find('}').unwrap_or(braced.len());
            (&braced[..close], close + 2)
        } else {
            (after.get(..4).unwrap_or(after), 4)
        };
        match u32::from_str_radix(digits, 16)
            .ok()
            .and_then(char::from_u32)
        {
            Some(c) => out.push(c),
            None => out.push_str(&rest[at..(at + 2 + len).min(rest.len())]),
        }
        rest = after.get(len..).unwrap_or("");
    }
    out.push_str(rest);
    out
}

/// Whether `program` holds a Flow `match` call (`%match`, unbound) more than once:
/// each authored one has its own span.
fn copies_flow_match(program: &Program<'_>) -> bool {
    use stylex_oxc_ast::visit::Visit;
    struct Seen(Vec<u32>);
    impl<'a> Visit<'a> for Seen {
        fn visit_identifier_reference(
            &mut self,
            ident: &stylex_oxc_ast::ast::IdentifierReference<'a>,
        ) {
            if ident.name == "%match" {
                self.0.push(ident.span.start);
            }
        }
    }
    let mut seen = Seen(Vec::new());
    seen.visit_program(program);
    let total = seen.0.len();
    seen.0.sort_unstable();
    seen.0.dedup();
    seen.0.len() != total
}

/// Maps parser coordinates through the intermediate text before upstream lookup.
pub(super) fn compose_input_source_map(
    mut output: SourcePreservingOutput,
    input: Option<&serde_json::Value>,
) -> Result<SourcePreservingOutput> {
    if let Some(input) = input {
        output.map = source_maps::compose_source_maps_with_options(
            &output.map,
            Some(input),
            source_maps::ComposeOptions {
                intermediate_positions: source_maps::IntermediatePositions::JavaScript,
                generated_source: Some(&output.code),
                // The emitter ends a generated line at every JavaScript line
                // terminator.
                javascript_generated_lines: true,
            },
        )?;
    }
    Ok(output)
}

/// Prints a whole program with the compiler's printer (SWC's codegen layout
/// with `Config::default()` and no comments): the hashbang, the directives,
/// then each statement.
pub(crate) fn print_program(program: &Program<'_>) -> Result<String> {
    let mut out = String::new();
    if let Some(hashbang) = &program.hashbang {
        out.push_str("#!");
        out.push_str(hashbang.value.as_str());
        out.push('\n');
    }
    for directive in &program.directives {
        out.push_str(&stylex_frontend_oxc::print_oxc::js_string_literal(
            directive.directive.as_str(),
        ));
        out.push_str(";\n");
    }
    for statement in &program.body {
        // Each statement prints with its line break.
        out.push_str(&stylex_frontend_oxc::print_oxc::print_statement(statement)?);
    }
    Ok(out)
}

/// Installs the core's printing hooks (`stylex_utils::front_end`): the
/// compiler's printer, so printed values match emitted code.
pub(super) fn install_core_hooks() {
    stylex_utils::front_end::install(stylex_utils::front_end::FrontEndHooks {
        print_program: |program, _style| print_program(program).map_err(|e| e.to_string()),
        print_expression: |expr, _style| {
            stylex_frontend_oxc::print_oxc::print_expression(expr).map_err(|e| e.to_string())
        },
        parse_flow: Some(|allocator, text| {
            let parsed = stylex_frontend_oxc::parse_program(
                allocator,
                text,
                Dialect::Flow,
                stylex_frontend_oxc::SourceType::Unambiguous,
            )
            .ok()?;
            let mut program = parsed.program;
            if let Some(flow) = &parsed.flow {
                stylex_frontend_oxc::flow_ast::apply(&mut program, allocator, text, flow);
            }
            Some(program)
        }),
    });
}

#[cfg(test)]
mod tests {
    use super::check_specifier_kinds;
    use stylex_frontend_oxc::flow::to_javascript;

    #[test]
    fn the_output_check_tells_typeof_from_type_specifiers() {
        let authored = "import x, {typeof Foo, type Bar} from 'm';";
        let facts = |text: &str| to_javascript(text).unwrap().facts;
        let check = |emitted: &str| {
            check_specifier_kinds(authored, &facts(authored), emitted, &facts(emitted))
        };
        assert!(check("import x, {typeof Foo, type Bar, y} from 'm';").is_ok());
        assert!(check("import x, {type Foo, type Bar} from 'm';").is_err());
        assert!(check("import x, {typeof Foo, typeof Bar} from 'm';").is_err());
        assert!(check("import x from 'm';").is_ok());
    }
}
