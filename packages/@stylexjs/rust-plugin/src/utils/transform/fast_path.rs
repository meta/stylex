//! Conservative check for modules the StyleX visitor cannot change; anything
//! it is unsure of goes through the ordinary compiler.
use crate::shared::StyleXTransformOptions;
use stylex_oxc_ast::{
    ast::{
        BindingIdentifier, IdentifierName, IdentifierReference, JSXIdentifier, LabelIdentifier,
        Program, Statement, StringLiteral, TemplateElement,
    },
    visit::Visit,
};

pub(super) fn may_transform(program: &Program<'_>, options: &StyleXTransformOptions) -> bool {
    let sx = match options.additional_options.get("sxPropName") {
        Some(serde_json::Value::Bool(false)) => None,
        Some(serde_json::Value::String(name)) => Some(name.as_str()),
        _ => Some("sx"),
    };
    let mut discovery = Discovery {
        options,
        sx,
        relevant: false,
    };
    discovery.visit_program(program);
    discovery.relevant
}

struct Discovery<'a> {
    options: &'a StyleXTransformOptions,
    sx: Option<&'a str>,
    relevant: bool,
}

impl Discovery<'_> {
    fn text(&mut self, text: &str) {
        self.relevant |= self.options.matches_source(text)
            || text == "@stylexjs/atoms"
            || self.sx == Some(text)
            || (self.options.runtime_injection_enabled()
                && text == self.options.runtime_injection_path())
            || (self.options.rewrite_aliases && super::is_theme_import(text));
    }

    fn name(&mut self, name: &str) {
        self.relevant |= self.sx == Some(name);
    }
}

/// SWC's walk met every `Str` (literals, sources, keys, directives), every `Ident` and
/// `IdentName` (references, bindings, labels, property and JSX names) and every template
/// element; oxc splits those into the kinds below.
impl<'a> Visit<'a> for Discovery<'_> {
    fn visit_string_literal(&mut self, value: &StringLiteral<'a>) {
        match value.value.as_str() {
            Some(text) => self.text(text),
            None => self.relevant = true,
        }
    }

    fn visit_identifier_reference(&mut self, value: &IdentifierReference<'a>) {
        self.name(value.name.as_str());
    }

    fn visit_binding_identifier(&mut self, value: &BindingIdentifier<'a>) {
        self.name(value.name.as_str());
    }

    fn visit_label_identifier(&mut self, value: &LabelIdentifier<'a>) {
        self.name(value.name.as_str());
    }

    fn visit_identifier_name(&mut self, value: &IdentifierName<'a>) {
        self.name(value.name.as_str());
    }

    fn visit_jsx_identifier(&mut self, value: &JSXIdentifier<'a>) {
        self.name(value.name.as_str());
    }

    fn visit_template_element(&mut self, value: &TemplateElement<'a>) {
        self.text(value.value.raw.as_str());
        if let Some(cooked) = &value.value.cooked {
            match cooked.as_str() {
                Some(text) => self.text(text),
                None => self.relevant = true,
            }
        }
    }

    fn visit_statements(&mut self, items: &stylex_oxc_ast::allocator::Vec<'a, Statement<'a>>) {
        for item in items {
            if self.relevant {
                break;
            }
            self.visit_statement(item);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::parser::{dialect_for_file, parse, SourceType};
    use stylex_oxc_ast::allocator::Allocator;

    #[test]
    fn a_theme_import_needs_the_compiler_only_under_rewrite_aliases() {
        let source = "import { tokens } from './tokens.stylex.js';export { tokens };";
        let allocator = Allocator::default();
        let parsed = parse(
            &allocator,
            source,
            dialect_for_file("proof.js"),
            SourceType::Module,
        )
        .unwrap();
        let mut options = StyleXTransformOptions::default();
        assert!(!may_transform(&parsed.program, &options));
        options.rewrite_aliases = true;
        assert!(may_transform(&parsed.program, &options));
    }

    #[test]
    fn discovery_is_a_conservative_no_change_proof() {
        let options = StyleXTransformOptions::default();
        for (source, relevant) in [
            (
                "import type {P} from './types';export const C=(p:P)=><Widget {...p}/>;",
                false,
            ),
            ("const value=1;export function read(){return value;}", false),
            ("import type {create} from '@stylexjs/stylex';", true),
            ("import 'stylex';", true),
            ("const view=<div sx={external}/>;", true),
            ("const view=_jsx('div',{sx:external});", true),
            ("const view=_jsx('div',{sx});", true),
            ("_$setAttribute(element,'sx',external);", true),
            ("const css=require('@stylexjs/atoms');", true),
        ] {
            let allocator = Allocator::default();
            let parsed = parse(
                &allocator,
                source,
                dialect_for_file("proof.tsx"),
                SourceType::Module,
            )
            .unwrap();
            assert_eq!(
                may_transform(&parsed.program, &options),
                relevant,
                "{source}"
            );
        }
    }
}
