# Values: the style transformers' input

The style transformers read plain values, not SWC expressions. The evaluator
still folds StyleX call arguments to SWC values; they are converted once, at a
small boundary, into the types of `crates/stylex-values`, and everything below
that point reads only those types.

## The model (`crates/stylex-values`)

No SWC or oxc dependency.

- `Node { value: Value, origin: Origin }`. Every node carries an `Origin`,
  the conversion it came from (`source`) and its index there. Only the front
  end that built the value reads it. A front end never reuses a source, so it
  can tell its own nodes from any other conversion's. `Origin::NONE` marks a
  value the compiler made itself.
- `Value`: `Null`, `Undefined`, `Bool`, `Number(f64)`, `String`,
  `IllFormedString` (a lone surrogate, as UTF-16), `BigInt` (decimal text),
  `Regex`, `JsxText`, `Array(Vec<Option<Element>>)`, `Object`, `Opaque`.
- `Object { props: Vec<Prop> }` keeps the properties in the order the
  evaluator produced them, repeats included. `Prop` is `KeyValue`, `Spread` or
  `Other` (method, getter, setter). `KeyValue { key, value, shorthand }`.
- `Key` keeps the key as written: `Ident`, `Str`, `IllFormedStr`, `Num`,
  `BigInt` or `Computed` (a literal, a template, a parenthesized key or another
  expression kind). Readers decide what a key kind or a repeat means, as the
  compiler's readers each did.
- `Opaque` is a value that is not plain data: an identifier (by name), a
  template literal, a binary expression, a call, a parenthesized value or
  another expression kind. It holds no AST node. The transformers ask the
  front end about it through `ValueHost`.

```rust
pub trait ValueHost {
  fn fail_at(&mut self, node: &Node, message: &str) -> !;   // error framed at the node's source
  fn resolve_ident(&mut self, node: &Node) -> Option<Node>; // the binding's initial value
  fn template_text(&mut self, node: &Node) -> String;       // a template with substitutions
  fn binary_number(&mut self, node: &Node) -> f64;          // a binary expression
}
```

The transformers take `&mut dyn StyleHost`, which is `ValueHost` plus
`StyleState`. `StyleState` is the part of the compiler state they read
(options, the export id a variable group is named from, and two caches). It has
no SWC types either, and `StateManager` implements it.

Theme references, CSS types, `firstThatWorks`, `when` markers and the names
`keyframes` and `positionTry` fold to are plain data by the time a transformer
reads them (strings, arrays and `{ syntax, value }` objects). The variable
group a theme overrides is passed beside the values, as `ThemeVarsInput`.

Readers that spell keys and literals the way the AST readers did, refusals
included, are in `stylex_structures::value_read` (`key_name`,
`key_name_lenient`, `literal_text`, `raw_value`, `string_text`,
`template_text`, `key_values`). `transform/tests/value_readers_test.rs`
checks them against the AST readers on every key and literal shape.

## The boundary

What a front end produces for each call, and where the SWC front end makes
it (`crates/stylex-transform/src/transform/value_host.rs`):

| Call | Input the transformer takes | SWC boundary |
| --- | --- | --- |
| `create` | `Vec<(Node, Vec<KeyValue>)>`, each namespace key with its properties | `create_namespaces` |
| `defineVars`, `defineConsts`, `keyframes`, `positionTry`, `viewTransitionClass`, nested variants | one object `Node` | `folded_object` |
| `createTheme`, `createThemeNested` | `ThemeVarsInput` and an overrides `Node` | `theme_vars_input`, `nested_theme_vars_input`, `folded_object` |
| `keyframes` / `positionTry` inside another call | one object `Node` | `fold_to_rule_name` (`transform/stylex/style_fns.rs`) |
| `props` arguments | one materialized `Node` | `parse_compiled_styles` |
| value validators | `Option<&Node>` (`None` when the value did not fold) | `materialized_node` |

`AstHost` numbers the nodes of each conversion in preorder
(`stylex_ast::ast::values::Numbering`) and keeps the expressions it read.
Each host takes a source no other host in the process has had, and refuses a
node from any other source.
`ValueHost` calls find the expression again by walking it in the same order
(`Finder`), so an error is framed at the same expression as before and an
identifier resolves through the same binding. A node the compiler made is
rebuilt as an expression (`node_to_expr`).

An evaluator that produces values directly implements `ValueHost` over its
own nodes and builds the inputs in the table without SWC.

## What still uses SWC in the core

- The evaluator and the boundary above (`evaluate_stylex_create_arg`,
  `value_host.rs`, `style_fns.rs`, the call files in `transform/stylex`).
- Call validation (`shared/utils/validators.rs`: argument counts, export
  names, code frames at calls).
- Output building: `js_to_ast`, `make_string_expression`, `member_expression`,
  `stylex_merge`, `add_source_map_data`, `parse_nullable_style`'s member and
  conditional reads, `fn_result`, `live_declarations`.
- `BaseCSSType`'s conversion to an expression, which the evaluator's
  `stylex.types` callback returns.
