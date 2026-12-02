# oxc front end: architecture

Status: design for review. Branch `oxc-front-end-port` of `mellyeliu/stylex`,
based on #2008 head `95538975`.

## What #2008 is today

Measured on `95538975` (lines of `.rs`, tests included).

| Layer | Crates | Lines | Uses SWC |
| --- | --- | --- | --- |
| CSS and rules | `stylex-css`, `stylex-css-parser`, `postcss-value-parser`, `stylex-constants`, `stylex-types`, `stylex-regex`, `stylex-macros`, `stylex-styleq`, `stylex-path-resolver`, `src/stylesheet` | ~35k | No (css-parser has 4 files that name SWC types) |
| Compiler core | `stylex-evaluator`, `stylex-state`, `stylex-transform`, `stylex-js`, `stylex-ast`, `stylex-structures`, `stylex-diagnostics`, `stylex-utils`, `stylex-atoms`, `stylex-state-index`, `stylex-nested-config`, `stylex-enums` | ~84k | AST types only, in ~68k lines of files |
| Root front end | `src/utils` parser, source-preserving emitter, source maps, pipeline, N-API | ~12k | Parser, resolver, codegen |

Two kinds of SWC dependence:

1. **SWC the library** (parser, `resolver`, codegen). It is confined to the root
   (`src/utils/parser*.rs`, `emit_node` in `src/utils/source_edits.rs`, the
   `resolver` call in `src/utils/transform/mod.rs`), plus one `Syntax` helper in
   `stylex-utils/src/swc.rs` and a test-only `resolver` in `stylex-transform`.
2. **SWC the AST data model** (`swc_ecma_ast`, `swc_common` spans and
   `SyntaxContext`, `swc_ecma_visit`, `swc_ecma_utils`). It runs through the
   whole core:
   - `EvaluateResultValue::Expr(Expr)` and `Map(IndexMap<Expr, ..>)` carry SWC
     expressions as evaluated values.
   - `StateManager` stores `VarDeclarator`s, `Rc<Expr>` initializers, `Id`
     (`Atom` + `SyntaxContext`) binding keys and `Span` indexes.
   - The style transformers (`stylex_create_set`, `stylex_define_vars`, ...)
     take `&EvaluateResultValue` plus `&mut StateManager` and a `FunctionMap`
     that can call back into evaluation, so style processing is not "data in,
     CSS out".
   - The transform is an SWC `VisitMut` over `Module`. Discovery of imports and
     calls, evaluation and rewriting happen in one traversal.
   - The emitter diffs the authored and compiled SWC modules and reprints only
     changed nodes, then reparses the output to verify it.

So the "AST-independent core" exists only for CSS generation, rule ordering,
priorities, the resolver and value normalizers (the first row). Discovery,
evaluation and rewriting cannot be split from the AST without rewriting them.

## The seam

### Chosen now: the AST data model is the interface (seam A)

The core keeps `swc_ecma_ast` as a plain owned IR: data types, spans as byte
positions, `SyntaxContext` as binding identity, and the visitors. Everything
that *produces* or *consumes* that IR moves behind a front end:

```rust
// crates/stylex-frontend: the contract
pub enum Dialect { Flow, JavaScript, TypeScript, Tsx }
pub enum SourceType { Module, Script, Unambiguous }

pub struct ParsedModule {      // what the core needs from a front end
    pub source_map: Lrc<SourceMap>,      // owns the text; spans index it
    pub file: Lrc<SourceFile>,
    pub comments: SingleThreadedComments, // leading/trailing by BytePos, SWC rules
    pub dialect: Dialect,
    pub source_type: SourceType,          // resolved for Unambiguous
    pub module: ir::Module,               // swc_ecma_ast, raw text filled in
}

pub trait FrontEnd {
    fn parse_module(&self, src: &str, file: &str, d: Dialect, t: SourceType) -> Result<ParsedModule>;
    fn parse_expr(&self, src: &str, file: &str, d: Dialect) -> Result<Box<ir::Expr>>;
    /// Binding identity: resolver semantics (one mark per scope,
    /// `unresolved` for globals, `top_level` for module bindings).
    fn bind(&self, m: &mut ParsedModule, unresolved: Mark, top_level: Mark);
    /// Text for one IR node the core generated (codegen).
    fn print(&self, node: PrintNode<'_>) -> Result<String>;
}
```

Front-end neutral and unchanged: the core, the source-preserving emitter
(it diffs IR, maps spans to byte ranges, builds source maps from text edits)
and the CSS layer.

What each front end implements:

| Step | SWC front end | oxc front end |
| --- | --- | --- |
| parse | `swc_ecma_parser` (Flow, TS, TSX) | `oxc_parser` 0.158, lowered to IR with spans, raw text and comments |
| bind | `swc_ecma_transforms_base::resolver` | `oxc_semantic` scopes mapped to marks |
| print | `swc_ecma_codegen` | IR raised to `oxc_ast`, `oxc_codegen` |
| verify output | reparse with SWC | reparse with oxc |
| source maps | edit-based writer in the emitter (shared) | same |

Stages for the oxc front end:

- A1: oxc parse and lowering; bind and print still through the SWC
  implementations (they are IR-generic). Gives full parity runs early.
- A2: oxc binder and oxc printer. After A2 the oxc build links no SWC parser,
  resolver or codegen. It still links `swc_ecma_ast`, `swc_common`,
  `swc_atoms`, `swc_ecma_visit` and `swc_ecma_utils` as the IR.

Why this seam: it is the only narrow one that exists. It moves no core logic,
so parity differences can only come from parsing, binding or printing, and the
SWC front end stays the oracle (differential IR tests: parse with both, compare
IR, spans, comments and binding shape).

Costs we accept for now: lowering allocates an SWC tree after oxc built its
own (expected to eat much of oxc's parse speed advantage), and the binary
still carries the SWC AST crates.

### Target: values as the interface (seam B)

The design the task asked for. The core takes data, not AST:

```rust
pub enum StyleValue {          // owned, front-end neutral
    Null, Undefined, Bool(bool), Number(f64), String(String),
    Array(Vec<StyleValue>), Object(IndexMap<String, StyleValue>),
    Var(ThemeRef), Dynamic(DynamicSlot),   // runtime value: param or expression slot
}
pub struct StyleXCall { kind: CallKind, span: Span, arg: StyleValue, decl_name: Option<String>, .. }
// core: fn create(calls, &CoreOptions) -> (CompiledObject, Vec<InjectedRule>) ... same for
// defineVars, createTheme, keyframes, positionTry, viewTransitionClass, defineConsts.
// front end: import discovery, call discovery, evaluation into StyleValue, rewrite, codegen.
```

What it takes in #2008:

- Rewrite the transformers (`stylex-transform/src/shared/transformers`,
  `utils/core/flatten_raw_style_object.rs`, `validators.rs`, `pre_rule*.rs`,
  `define_vars_utils.rs`, ~6k lines) to read `StyleValue` and a small
  `CoreContext` (options, hashing, rule registry) instead of
  `EvaluateResultValue` and `StateManager`.
- Split `StateManager` into AST-free state (options, injected rules, theme
  registry) and front-end state (declarations, bindings, memo).
- Port or replace the evaluator (`stylex-evaluator`, `stylex-state`,
  `stylex-js`: ~45k lines) on oxc. `oj_stylex` has an oxc evaluator of ~5k
  lines with an owned value model (`eval/value.rs`) close to `StyleValue`, but
  its semantics differ from #2008's (the README lists 14 deliberate
  differences from Babel that #2008 evaluates).

Seam B is a multi-week rewrite of the core with real parity risk. It should
follow seam A, which provides the harness to measure it.

## Flow

oxc does not parse Flow. With the oxc front end, `Dialect::Flow` input must be
stripped to JavaScript first (a cached Flow-to-JS step, as Babel's parser is
used today). Parity results report Flow-only cases separately.

## Selection

- Cargo features `frontend-swc` (default) and `frontend-oxc`; both can be on.
- Runtime: option `__frontEnd: "swc" | "oxc"`, else env `STYLEX_FRONT_END`,
  else SWC. The N-API addon and the Babel adapter pass options through, so the
  Babel parity suite runs against either front end with no harness change.
