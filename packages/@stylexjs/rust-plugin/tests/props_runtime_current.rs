use stylex_oxc_ast::{
    allocator::Allocator,
    ast::*,
    visit::{walk, Visit},
};
use stylex_swc_plugin::{RuntimeInjectionOption, StyleXTransformOptions, TransformOutput};
#[path = "support/current_babel.rs"]
mod current_babel;

fn transform_source(
    source: &str,
    filename: &str,
    options: &StyleXTransformOptions,
) -> anyhow::Result<TransformOutput> {
    let output = stylex_swc_plugin::transform_source(source, filename, options)?;
    current_babel::assert_babel(source, filename, serde_json::to_value(options)?, &output);
    Ok(output)
}

fn transform(source: &str) -> TransformOutput {
    current_babel::transform(source, "fixture.js", &StyleXTransformOptions::default())
}
/// Reads generated code back with the oxc front end, into an arena that lives
/// for the rest of the test.
fn module(code: &str) -> &'static Program<'static> {
    let allocator: &'static Allocator = Box::leak(Box::default());
    let text = allocator.alloc_str(code);
    let parsed = stylex_frontend_oxc::parse_program(
        allocator,
        text,
        stylex_frontend_oxc::Dialect::JavaScript,
        stylex_frontend_oxc::SourceType::Module,
    )
    .expect("valid generated program");
    allocator.alloc(parsed.program)
}
/// The name a `let`/`const`/`var` declarator binds, when it binds one name.
fn declared_name<'a>(declarator: &VariableDeclarator<'a>) -> Option<&'a str> {
    declarator
        .id
        .get_binding_identifier()
        .map(|binding| binding.name.as_str())
}
fn initializer(output: &TransformOutput, name: &str) -> &'static Expression<'static> {
    for item in &module(&output.code).body {
        if let Statement::VariableDeclaration(vars) = item {
            for var in &vars.declarations {
                if declared_name(var) == Some(name) {
                    return var.init.as_ref().expect("initializer");
                }
            }
        }
    }
    panic!("missing {name}: {}", output.code)
}
fn class(output: &TransformOutput, value: &str) -> String {
    output
        .metadata_stylex
        .iter()
        .find(|rule| rule.1.ltr.contains(value))
        .expect("CSS rule")
        .0
        .clone()
}
fn unparen<'b, 'a>(expression: &'b Expression<'a>) -> &'b Expression<'a> {
    match expression {
        Expression::ParenthesizedExpression(paren) => unparen(&paren.expression),
        _ => expression,
    }
}
/// A plain `key: value` property (SWC's `Prop::KeyValue`): not shorthand, a
/// method or an accessor.
fn key_value<'b, 'a>(prop: &'b ObjectPropertyKind<'a>) -> Option<&'b ObjectProperty<'a>> {
    match prop {
        ObjectPropertyKind::ObjectProperty(prop)
            if prop.kind == PropertyKind::Init && !prop.method && !prop.shorthand =>
        {
            Some(prop)
        }
        _ => None,
    }
}
/// The name a key spells as an identifier or a string, when it is not computed.
fn key_name<'b>(prop: &'b ObjectProperty<'_>) -> Option<&'b str> {
    if prop.computed {
        return None;
    }
    match &prop.key {
        PropertyKey::StaticIdentifier(name) => Some(name.name.as_str()),
        PropertyKey::StringLiteral(name) => name.value.as_str(),
        _ => None,
    }
}
fn has_call(
    output: &TransformOutput,
    object: Option<&str>,
    method: &str,
    argument: Option<&str>,
) -> bool {
    struct Calls<'a> {
        object: Option<&'a str>,
        method: &'a str,
        argument: Option<&'a str>,
        found: bool,
    }
    impl<'a> Visit<'a> for Calls<'_> {
        fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
            let matches = match (self.object, unparen(&call.callee)) {
                (None, Expression::Identifier(ident)) => ident.name.as_str() == self.method,
                (Some(object), Expression::StaticMemberExpression(member)) => {
                    matches!(unparen(&member.object),Expression::Identifier(ident) if ident.name.as_str()==object)
                        && member.property.name.as_str() == self.method
                }
                _ => false,
            };
            if matches
                && self.argument.is_none_or(|wanted| {
                    call.arguments.first().and_then(Argument::as_expression).is_some_and(
            |arg| matches!(unparen(arg),Expression::Identifier(ident) if ident.name.as_str()==wanted),
          )
                })
            {
                self.found = true;
            }
            walk::walk_call_expression(self, call);
        }
    }
    let mut calls = Calls {
        object,
        method,
        argument,
        found: false,
    };
    calls.visit_program(module(&output.code));
    calls.found
}
fn has_jsx_attr(output: &TransformOutput, tag: &str, name: &str) -> bool {
    struct Attributes<'a> {
        tag: &'a str,
        name: &'a str,
        found: bool,
    }
    impl<'a> Visit<'a> for Attributes<'_> {
        fn visit_jsx_opening_element(&mut self, element: &JSXOpeningElement<'a>) {
            let tag = match &element.name {
                JSXElementName::Identifier(tag) => Some(tag.name.as_str()),
                JSXElementName::IdentifierReference(tag) => Some(tag.name.as_str()),
                _ => None,
            };
            if tag == Some(self.tag) && element.attributes.iter().any(|attr|matches!(attr,JSXAttributeItem::Attribute(attr) if matches!(&attr.name,JSXAttributeName::Identifier(name) if name.name.as_str()==self.name))) { self.found=true; }
            walk::walk_jsx_opening_element(self, element);
        }
    }
    let mut attrs = Attributes {
        tag,
        name,
        found: false,
    };
    attrs.visit_program(module(&output.code));
    attrs.found
}
fn object_field(expression: &Expression, name: &str) -> Option<String> {
    let Expression::ObjectExpression(object) = unparen(expression) else {
        panic!("expected object, got {expression:?}")
    };
    object.properties.iter().find_map(|prop| {
        let kv = key_value(prop)?;
        if key_name(kv)? != name {
            return None;
        };
        let Expression::StringLiteral(value) = &kv.value else {
            return None;
        };
        value.value.as_str().map(str::to_owned)
    })
}
fn branches<'a>(expression: &'a Expression<'a>) -> Vec<&'a Expression<'a>> {
    let Some(member) = unparen(expression).as_member_expression() else {
        panic!("expected conditional lookup")
    };
    let Expression::ObjectExpression(object) = unparen(member.object()) else {
        panic!("expected conditional table")
    };
    object
        .properties
        .iter()
        .map(|prop| {
            let Some(kv) = key_value(prop) else { panic!() };
            &kv.value
        })
        .collect()
}
const STYLES: &str = "import * as stylex from '@stylexjs/stylex'; const styles=stylex.create({red:{color:'red'},blue:{color:'blue'}});";

#[test]
fn conditionals_preserve_argument_precedence_for_props_and_legacy() {
    let output = transform(&format!(
    "{STYLES} const p=stylex.props(flag && styles.red,styles.blue); const c=stylex(flag && styles.red,styles.blue);"
  ));
    let blue = class(&output, "color:blue");
    for branch in branches(&initializer(&output, "p")) {
        assert_eq!(object_field(branch, "className"), Some(blue.clone()));
    }
    for branch in branches(&initializer(&output, "c")) {
        assert!(
            matches!(branch,Expression::StringLiteral(value) if value.value.as_str() == Some(blue.as_str()))
        );
    }
}
#[test]
fn array_ternary_branches_are_not_reversed() {
    // Babel leaves arrays in legacy calls for the runtime.
    let styles = STYLES.replacen("import * as stylex", "import stylex", 1);
    let output = transform(&format!(
        "{styles} const c=stylex([flag?styles.red:styles.blue]);"
    ));
    let init = initializer(&output, "c");
    let Expression::CallExpression(call) = unparen(init) else {
        panic!("legacy array must remain a runtime call")
    };
    let Some(Expression::ArrayExpression(array)) = call.arguments[0].as_expression().map(unparen)
    else {
        panic!("array")
    };
    let Some(Expression::ConditionalExpression(conditional)) =
        array.elements[0].as_expression().map(unparen)
    else {
        panic!("ternary")
    };
    assert!(
        matches!(unparen(&conditional.consequent),Expression::StaticMemberExpression(member) if member.property.name=="red")
    );
    assert!(
        matches!(unparen(&conditional.alternate),Expression::StaticMemberExpression(member) if member.property.name=="blue")
    );
}
#[test]
fn fifth_conditional_keeps_runtime_call_instead_of_exponential_table() {
    let output = transform(&format!(
    "{STYLES} const p=stylex.props(a&&styles.red,b&&styles.red,c&&styles.red,d&&styles.red,e&&styles.red);"
  ));
    assert!(matches!(
        initializer(&output, "p"),
        Expression::CallExpression(_)
    ));
}
#[test]
fn shadowed_styles_and_imports_are_not_inlined() {
    let source = format!(
    "{STYLES} function render(styles){{return stylex.props(styles.red)}} function unrelated(stylex){{return stylex.props(styles.red)}}"
  );
    let output = stylex_swc_plugin::transform_source(
        &source,
        "fixture.js",
        &StyleXTransformOptions::default(),
    )
    .unwrap();
    // Babel compiles shadowed names unsafely; this pins the binding-safe output.
    current_babel::assert_authored(
    "import * as stylex from '@stylexjs/stylex';const styles={red:{kMwMTN:\"x1e2nbdu\",$$css:true}};function render(styles){return stylex.props(styles.red)}function unrelated(stylex){return stylex.props(styles.red)}",
    "fixture.js",
    &output,
  );
    struct Calls(usize);
    impl<'a> Visit<'a> for Calls {
        fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
            self.0 += 1;
            walk::walk_call_expression(self, call);
        }
    }
    let mut calls = Calls(0);
    calls.visit_program(module(&output.code));
    assert_eq!(calls.0, 2);
}
#[test]
fn mutated_array_retains_runtime_semantics() {
    let output = transform(&format!(
        "{STYLES} const list=[styles.red];list.push(styles.blue);const p=stylex.props(list);"
    ));
    assert!(matches!(
        initializer(&output, "p"),
        Expression::CallExpression(_)
    ));
}
#[test]
fn array_bindings_do_not_leak_across_functions() {
    let output = transform(&format!(
    "{STYLES} function a(){{const list=[styles.red];return stylex.props(list)}}function b(list){{return stylex.props(list)}}"
  ));
    assert!(output.code.contains("return stylex.props(list)"));
}
#[test]
fn runtime_import_reuse_and_collision_avoidance() {
    let options = StyleXTransformOptions {
        runtime_injection: RuntimeInjectionOption::Bool(true),
        ..Default::default()
    };
    let output=transform_source(&format!("import inject from '@stylexjs/stylex/lib/stylex-inject';{STYLES}const p=stylex.props(styles.red);"),"fixture.js",&options).unwrap();
    assert!(has_call(&output, None, "_inject2", None));
    assert!(output.code.contains("default as _inject"));
    let output = transform_source(
        &format!("const _inject=1,_inject2=2;{STYLES}const p=stylex.props(styles.red);"),
        "fixture.js",
        &options,
    )
    .unwrap();
    assert!(output.code.contains("import _inject3 from"));
}
#[test]
fn named_runtime_import_and_directive_prologue() {
    let options: StyleXTransformOptions = serde_json::from_value(
        serde_json::json!({"runtimeInjection":{"from":"custom-inject","as":"inject"}}),
    )
    .unwrap();
    let output = transform_source(
        &format!("'use client';{STYLES}const p=stylex.props(styles.red);"),
        "fixture.js",
        &options,
    )
    .unwrap();
    let parsed = module(&output.code);
    // oxc holds the prologue apart from the body, so the directive leads the module.
    assert!(
        matches!(parsed.directives.first(),Some(directive) if directive.expression.value.as_str()==Some("use client"))
    );
    assert!(parsed.body.iter().any(|item| matches!(item,Statement::ImportDeclaration(import) if import.source.value.as_str()==Some("custom-inject") && matches!(import.specifiers.as_ref().and_then(|specifiers| specifiers.first()),Some(ImportDeclarationSpecifier::ImportSpecifier(named)) if matches!(&named.imported, ModuleExportName::IdentifierName(name) if name.name=="inject")))));
}
#[test]
fn sx_is_intrinsic_only_and_false_disables_it() {
    let output = transform(&format!(
    "{STYLES} const a=<div sx={{styles.red}}/>;const b=<Component sx={{styles.red}}/>;const c=<div sx={{external}}/>;"
  ));
    assert!(has_jsx_attr(&output, "div", "className"));
    assert!(has_jsx_attr(&output, "Component", "sx"));
    assert!(has_call(&output, Some("stylex"), "props", Some("external")));
    let options: StyleXTransformOptions =
        serde_json::from_value(serde_json::json!({"sxPropName":false})).unwrap();
    let output = transform_source(
        &format!("{STYLES} const a=<div sx={{styles.red}}/>;"),
        "fixture.js",
        &options,
    )
    .unwrap();
    assert!(output.code.contains("sx={styles.red}"));
}
#[test]
fn sx_creates_a_hygienic_visible_runtime_import_when_namespace_is_shadowed() {
    let output = transform(
    "import * as stylex from '@stylexjs/stylex';function render(stylex){return <div sx={external}/>}",
  );
    assert!(output.code.contains("import * as _stylex from"));
    assert!(has_call(
        &output,
        Some("_stylex"),
        "props",
        Some("external")
    ));
}
#[test]
fn custom_sx_name_and_named_only_runtime_import() {
    let options: StyleXTransformOptions =
        serde_json::from_value(serde_json::json!({"sxPropName":"css"})).unwrap();
    let output=transform_source("import {create} from '@stylexjs/stylex';const a=<div css={external}/>;const b=<div sx={external}/>;","fixture.js",&options).unwrap();
    assert!(has_call(
        &output,
        Some("_stylex"),
        "props",
        Some("external")
    ));
    assert!(output.code.contains("sx={external}"));
}
#[test]
fn unrelated_default_marker_is_not_treated_as_stylex() {
    let output = transform(&format!(
        "{STYLES}const p=stylex.props(other.defaultMarker());"
    ));
    assert!(matches!(
        initializer(&output, "p"),
        Expression::CallExpression(_)
    ));
}
#[test]
fn atoms_static_and_dynamic_paths_use_native_core() {
    let output = transform(
    "import * as css from '@stylexjs/atoms';import * as stylex from '@stylexjs/stylex';const p=stylex.props(css.display.flex);const q=stylex.props(css.color(value));",
  );
    assert!(object_field(&initializer(&output, "p"), "className").is_some());
    assert!(output
        .metadata_stylex
        .iter()
        .any(|rule| rule.1.ltr.contains("display:flex")));
    assert!(output
        .metadata_stylex
        .iter()
        .any(|rule| rule.1.ltr.starts_with("@property --x-color")));
    assert!(output.code.contains("value"));
}
#[test]
fn theme_result_const_is_inlined_but_never_pruned() {
    let options: StyleXTransformOptions =
        serde_json::from_value(serde_json::json!({"unstable_moduleResolution":{"type":"haste"}}))
            .unwrap();
    let output=transform_source("import * as stylex from '@stylexjs/stylex';export const vars=stylex.defineVars({color:'red'});const theme=stylex.createTheme(vars,{color:'blue'});const styles=stylex.create({a:{color:'green'}});const p=stylex.props(styles.a,theme);","fixture.stylex.js",&options).unwrap();
    let theme = initializer(&output, "theme");
    let Expression::ObjectExpression(object) = unparen(theme) else {
        panic!()
    };
    let classes = object
        .properties
        .iter()
        .find_map(|prop| match &key_value(prop)?.value {
            Expression::StringLiteral(value) => value.value.as_str().map(str::to_owned),
            _ => None,
        })
        .unwrap();
    assert_eq!(
        object_field(&initializer(&output, "p"), "className"),
        Some(format!("{} {classes}", class(&output, "color:green")))
    );
    assert!(!module(&output.code).body.iter().any(|item|matches!(item,Statement::VariableDeclaration(vars)if vars.declarations.iter().any(|var|declared_name(var)==Some("styles")))));
}
#[test]
fn babel_uid_sequence_is_preserved_for_thirteen_production_hoists() {
    let mut source =
        "import * as css from '@stylexjs/atoms';import * as stylex from '@stylexjs/stylex';"
            .to_owned();
    for index in 0..13 {
        source.push_str(&format!("stylex.props(css.color(value{index}));"));
    }
    let output = transform(&source);
    let names = module(&output.code)
        .body
        .iter()
        .filter_map(|item| match item {
            Statement::VariableDeclaration(vars) => Some(vars),
            _ => None,
        })
        .flat_map(|vars| vars.declarations.iter())
        .filter_map(|var| match declared_name(var) {
            Some(name) if name.starts_with("_temp") => Some(name.to_string()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        names,
        vec![
            "_temp", "_temp2", "_temp3", "_temp4", "_temp5", "_temp6", "_temp7", "_temp8",
            "_temp9", "_temp0", "_temp1", "_temp10", "_temp11"
        ]
    );
}
#[test]
fn runtime_null_slots_follow_ordered_prefixes_and_real_escapes() {
    let options: StyleXTransformOptions =
        serde_json::from_value(serde_json::json!({"styleResolution":"application-order"})).unwrap();
    let source =
        "import * as stylex from '@stylexjs/stylex';const styles=stylex.create({a:{padding:4}});";
    let count = |suffix: &str| {
        let output =
            transform_source(&format!("{source}{suffix}"), "fixture.js", &options).unwrap();
        let init = initializer(&output, "styles");
        let Expression::ObjectExpression(object) = unparen(init) else {
            panic!()
        };
        let namespace = object
            .properties
            .iter()
            .find_map(|property| {
                let kv = key_value(property)?;
                (key_name(kv)? == "a").then_some(&kv.value)
            })
            .unwrap();
        let Expression::ObjectExpression(object) = unparen(namespace) else {
            panic!()
        };
        object.properties.len()
    };
    assert_eq!(count("const p=stylex.props(styles.a,external);"), 2);
    assert!(count("const p=stylex.props(external,styles.a);") > 2);
    assert!(count("const p=stylex.props(styles.a,external);console.log(styles.a);") > 2);
}
#[test]
fn define_vars_evaluates_current_static_spreads_and_shorthand() {
    let options: StyleXTransformOptions =
        serde_json::from_value(serde_json::json!({"unstable_moduleResolution":{"type":"haste"}}))
            .unwrap();
    let output=transform_source("import * as stylex from '@stylexjs/stylex';const color='red';const base={accent:'blue'};export const tokens=stylex.defineVars({...base,color,space:10});","fixture.stylex.js",&options).unwrap();
    let rules = output
        .metadata_stylex
        .iter()
        .map(|rule| rule.1.ltr.as_str())
        .collect::<String>();
    assert!(rules.contains(":blue;"));
    assert!(rules.contains(":red;"));
    assert!(rules.contains(":10;"));
}
#[test]
fn define_vars_rejects_methods_and_getters_on_production_path() {
    let options: StyleXTransformOptions =
        serde_json::from_value(serde_json::json!({"unstable_moduleResolution":{"type":"haste"}}))
            .unwrap();
    for value in ["{get color(){return 'red'}}", "{color(){return 'red'}}"] {
        let error=transform_source(&format!("import * as stylex from '@stylexjs/stylex';const color='red';export const tokens=stylex.defineVars({value});"),"fixture.stylex.js",&options).expect_err("invalid shape");
        assert!(error.to_string().contains("Only static values"));
    }
}
