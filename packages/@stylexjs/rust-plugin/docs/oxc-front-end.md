# oxc front end: architecture

Status: reviewed (gpt-6.1-sol, approve with changes; changes folded in
below). Branch `oxc-front-end-port` of `mellyeliu/stylex`, based on #2008 head
`95538975`.

## What #2008 is today

Measured on `95538975` (lines of `.rs`, tests included).

| Layer | Crates | Lines | Uses SWC |
| --- | --- | --- | --- |
| CSS and rules | `stylex-css`, `stylex-css-parser`, `postcss-value-parser`, `stylex-constants`, `stylex-types`, `stylex-regex`, `stylex-macros`, `stylex-styleq`, `stylex-path-resolver`, `src/stylesheet` | ~35k | No (css-parser has 4 files that name SWC types) |
| Compiler core | `stylex-evaluator`, `stylex-state`, `stylex-transform`, `stylex-js`, `stylex-ast`, `stylex-structures`, `stylex-diagnostics`, `stylex-utils`, `stylex-atoms`, `stylex-state-index`, `stylex-nested-config`, `stylex-enums` | ~84k | AST types only, in ~68k lines of files |
| Root front end | `src/utils` parser, source-preserving emitter, source maps, pipeline, N-API | ~12k | Parser, resolver, codegen |

Two kinds of SWC dependence:

1. **SWC the library** (parser, `resolver`, codegen, `strip`). Mostly in the
   root (`src/utils/parser*.rs`, `emit_node` in `src/utils/source_edits.rs`,
   the `resolver` call in `src/utils/transform/mod.rs`). Also in the core:
   - `stylex-diagnostics/src/code_frame.rs` reparses the module, runs SWC's
     TypeScript `strip` and prints, to locate error frames.
   - `stylex-state/src/evaluate_result_value.rs` prints expressions with SWC
     codegen when a value is serialized.
   - `stylex-ast/src/ast/convertors.rs` checks property keys with
     `Ident::verify_symbol` and the parser's reserved-word table.
   - `stylex-utils/src/swc.rs` maps filenames to SWC `Syntax`.
   - `stylex-transform` builds a public test pass with `resolver`.
   These stay on SWC in stage A and are listed as residual SWC use.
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
    /// Parse and lower. With `bind`, identifiers already carry contexts with
    /// SWC resolver semantics (computed before the parser's arena is dropped).
    fn parse_module(&self, src: &str, file: &str, d: Dialect, t: SourceType,
                    bind: Option<(Mark, Mark)>) -> Result<ParsedModule, ParseFailure>;
    fn parse_expr(&self, src: &str, file: &str, d: Dialect) -> Result<Box<ir::Expr>, ParseFailure>;
    /// Text for one IR node the core generated (codegen).
    fn print(&self, node: PrintNode<'_>) -> Result<String>;
}
// oxc only: lower a Program comb already parsed, so comb does not parse twice.
pub fn lower_program(program: &oxc::Program, scoping: Option<&oxc::Scoping>, file: &SourceFile, ...) -> ir::Module;
```

Contract details:

- Spans: UTF-8 byte offsets, half open, `file.start_pos + offset` (nonzero
  base). Dummy spans only where the SWC parser makes them.
- Raw text: `raw` on strings, numbers, bigints, templates and JSX text as the
  SWC parser fills it. Strings keep lone surrogates (`Wtf8Atom`).
- Comments: the SWC lexer's leading/trailing placement, proven by the
  differential test, including comment-only files, EOF comments, shebangs and
  `/*#__PURE__*/` annotations.
- Errors: `ParseFailure { message, start, end }`. Messages differ by parser and
  are not part of parity; ranges are.
- Source type: requested and resolved mode both kept (`Unambiguous` resolves).
- Limits: the oxc path runs under the same stack and nesting bounds as the SWC
  path. Parse, lowering, printing and drop recurse; adversarial depth tests
  (parens, types, member chains, patterns) run in a subprocess.
- Input source maps compose once, in the shared emitter.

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
- A2: binder from `oxc_semantic`, applied during lowering, and printer through
  `oxc_codegen`. The printer must match the SWC printer's bytes for the node
  shapes the core generates (`source_edits.rs` controls literals and grouping
  before printing), checked on every node the parity suite prints.
- A3: route the residual core uses (code frames, value serialization, key
  checks) through the front end, and make the SWC parser, resolver and codegen
  optional features. Only then does an oxc-only build link no SWC library code.
  It still links `swc_ecma_ast`, `swc_common`, `swc_atoms`, `swc_ecma_visit`
  and `swc_ecma_utils` as the IR.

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

oxc does not parse Flow, and stripping Flow would break the preservation
contract (#2008 keeps type annotations in its output). So `Dialect::Flow`
input (every `.js` file, as Babel's `flow` plugin is on for them) is first
parsed by oxc as JavaScript with JSX. Plain JavaScript gives the same IR. If
oxc rejects it, the file falls back to the SWC Flow parser and is counted as a
Flow fallback. A Flow-to-JS pre-step for comb is a separate pipeline with its
own source map, not part of front-end parity.

## Parity gates

1. Differential IR test (`examples/frontend_diff.rs`): parse with both, compare
   the IR dump (spans, raw text, comments). Target: identical on the corpus.
2. Binding: same equivalence classes as SWC's resolver (A2).
3. Cross-parse: oxc reparses SWC output and the reverse.
4. Native output: replay every transform call the Babel suite makes, through
   both front ends, and compare code, map, metadata and diagnostics bytes.
5. Jest outcomes of the Babel suite and the Rust and Node suites, per front end.

## Selection

- Runtime: option `__frontEnd: "swc" | "oxc"`, else env `STYLEX_FRONT_END`,
  else SWC. The N-API addon and the Babel adapter pass options through, so the
  Babel parity suite runs against either front end with no harness change.
- The selection is thread-local for the duration of one transform, restored on
  unwind, so a nested transform from a host callback uses its own.
- Cargo feature `frontend-oxc` (default on in this branch). The SWC front end
  is always built until A3.
