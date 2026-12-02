# oxc front end: architecture

Status: stages A1 to A3 implemented. Design reviewed (gpt-6.1-sol, approve
with changes; changes folded in below). Branch `oxc-front-end-port` of
`mellyeliu/stylex`, based on #2008 head `95538975`.

## Results (measured, Linux x86_64, Rust 1.99.1)

Parity:

| Suite | oxc (default build) | oxc-only build |
| --- | --- | --- |
| Babel plugin suite on the addon | 1010 pass, 64 skip, 891 / 891 snapshots | 1010 pass, 64 skip, 891 / 891 snapshots |
| Node suites | 240 / 240 | 237 / 240 (raw JSX text, SWC error wording, SWC stack-limit wording) |
| `cargo test --workspace` | 3378 pass, 1 fail | 3169 pass, 1 fail |
| Babel-suite transform calls against the SWC front end, byte-identical code, map, metadata, errors | 912 / 912 | 912 / 912 |

- Measured with Flow read by Flow's parser (see Flow). Before that, the
  oxc-only build failed the 2 Flow tests of the Babel suite and their 2
  calls, 3 more Node tests (Hermes ASTs, `as` casts, parser overrides) and 2
  more `cargo test` tests.
- The one `cargo test` failure (`width_order_is_total_and_context_aware`)
  also fails on #2008's head.
- IR differential (`examples/frontend_diff.rs`), IR dump with spans, raw text
  and comments: Babel-suite sources 707 / 707 identical, stylex repo files
  768 / 768 (14 files both parsers reject).
- Binding (`frontend_diff --bind`): oxc lowering plus binder against SWC
  parser plus resolver, same partitions for every identifier and scoped node
  on the same files, on the 41 namespace files in
  `crates/stylex-frontend-oxc/tests/namespaces` (1,047 items), and on 1,048
  TypeScript files with namespaces, modules or `import x =` aliases from
  `node_modules` (293,718 items).
- Printer: every printed node captured from the test suites (1,435) and every
  node of 2,524 parsed files byte-identical to SWC codegen.

Coverage: the default build hands some input to SWC (Flow the oxc front end
does not support, raw `>`/`}` in JSX text, input past the nesting bounds). The
oxc-only build has no such fallback, so its column is the pure oxc result.
TypeScript namespaces of every shape bind in the oxc front end (see Binder).

Speed (`examples/bench_frontends.rs --features bench-mimalloc`, the addon's
allocator, median of 10 per file, single thread, warm, front-end order
alternated, two whole-corpus runs; only files both front ends compile, all to
identical code):

| Corpus | Files (excluded) | SWC ms/file | oxc ms/file | oxc / SWC |
| --- | --- | --- | --- | --- |
| stylex repo files | 730 (52) | 3.02 to 3.04 | 2.83 to 2.90 | 0.94 to 0.95 |
| Babel-suite sources, default options | 485 (222) | 0.116 to 0.118 | 0.112 to 0.114 | 0.96 to 0.97 |

Parsing is about 10% of a compile; the shared core and emitter take the rest.
oxc parses about 3x faster than SWC. Lowering to the IR costs about as much
again (0.9x to 1.6x oxc's parse, by corpus), so parse plus lowering plus
binding is about 20% cheaper than SWC's parse plus resolver. These are
single-thread warm numbers on the measured corpora, not build throughput.

Addon size (release cdylib, `--features node`, stripped): SWC only
17,970,296 bytes; both front ends 21,180,664; oxc only 17,573,816. Flow's
parser adds about 1.7 MB to each build with oxc (before it: 17,939,256,
19,472,440 and 15,863,288).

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
  path, plus its own stack bounds (see Limits and early errors). Parse,
  lowering, printing and drop recurse; adversarial depth tests run in a
  subprocess on both front ends.
- Early errors: the oxc front end rejects what SWC's parser rejects and oxc's
  parser leaves to its semantic pass (see Limits and early errors).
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
contract (#2008 keeps type annotations in its output). `Dialect::Flow` input
(every non-TypeScript file: the compiler turns on Babel's `flow` grammar with
`all`, enums and components for them, as before) goes through
`crates/stylex-frontend-oxc/src/flow.rs`:

1. Fast path: oxc parses the original text as JavaScript with JSX. Flow
   syntax fails to parse as JavaScript, except call type arguments
   (`f<T>(x)` reads as comparisons) and `component` or `declare` before a
   line break at the start of a statement (`declare\nvar x`), which token
   guards send on. A file oxc accepts has no Flow syntax and is done. If
   Flow's parser then rejects a file a guard sent on, the guard's error is
   the file's error.
2. Otherwise Flow's own parser (`crates/flow-parser`, vendored from
   facebook/flow) reads the file, and its Flow-only syntax is replaced with
   spaces: the result has the same byte length and every other byte,
   comments and line breaks included, at the same offset.
3. oxc parses that text. Its spans index the original text, which the
   `SourceFile` holds, so the emitter splices edits into the original and
   the output keeps every type, with exact spans and source maps.

Constructs that are not just types are rewritten in place, so oxc binds them
as Flow does:

| Flow | JavaScript oxc reads | IR |
| --- | --- | --- |
| `enum E of string {A = 'a', B}` | `let  E=[         'a',  ]` | `TsEnumDecl`, from facts |
| `component C(a: T, 'b' as b = 1, ...r: R) renders X {}` | `function  C(a   ,          b = 1, ...r   )           {}` | one object pattern of the props, from facts |
| `hook useX(a) {}` | `function useX(a) {}` (4 bytes longer: offset map) | `FnDecl`, as SWC |
| `match (x) { P => e, ... }` | `[(x), (bindings) => (e), ...]` (longer: offset map) | a call of the unbound `%match` |
| `match (x) { P => {...} }` (statement) | `{(x); {let [bindings]=0; {...}}}` (longer: offset map) | blocks |
| `import type A`, `import {typeof B}` | keyword blanked | `type_only` set, from facts |
| `(x: T)`, `x as T`, `x as const`, `x satisfies T` | annotation blanked | `TsAs`, `TsConstAssertion`, `TsSatisfies` |
| annotations, `?`, type parameters and arguments, return types, `%checks`, `implements`, variance, `this` parameters | blanked | opaque types where SWC keeps one (below) |
| `type`, `opaque type`, `interface`, `declare ...`, `export type`, `declare` fields | statement blanked | none |

- A `match` case's pattern becomes a destructuring pattern of its bindings
  (`{k: const v}` becomes `{k: v}`); a constant pattern becomes the default
  of an empty object pattern (`{}=Foo.A`), so its references stay
  expressions. An expression case is an arrow (Flow allows no `await` or
  `yield` there), and the IR makes the whole expression a call the core
  cannot evaluate. A statement case is a block, so `var`, `return`, `break`,
  `continue` and `await` keep their meaning; its argument statement is a
  `%match` call too. The emitter prints a `match` only from the original
  text: a transform that copies one (the same `%match` twice in its
  output, as a dynamic style does) is refused before emission.
  Neither the SWC Flow parser nor Babel's flow plugin reads `match`.
  Bindings inside `|` alternatives and `as` or instance patterns nested in
  another pattern are unsupported.
- A blanked statement leaves a `;` when the next statement could otherwise
  continue the previous one (Unicode whitespace included), and so does a
  blanked class member after a field initializer and a cast type before
  `(`, `[` or a template on the next line. The lowering ends the previous
  node where SWC ends it. A blanked statement before a string statement in
  a program or function body leaves a `;` too, so the string does not
  become a directive; it stays in the IR as an empty statement. Under `sourceType:
  'unambiguous'`, a file whose only module syntax is `export type` stays a
  module.
- Line breaks blanked in an arrow's type parameters or return type become
  spaces (JavaScript allows none before `=>`). A comment that needs its line
  break there is blanked too and added back to the file's comments.
- Facts (`FlowFacts`) carry what the JavaScript text cannot: type-only
  imports, enum members, component props, the spans SWC gives over type
  syntax (a parameter over its annotation, a declarator over a cast, an
  arrow over its type parameters, with SWC's arrow-parameter quirks), and the
  ranges of every type the IR keeps.
- Opaque types: the emitter reprints some authored nodes (a dynamic style's
  arrow) and keeps their annotations by reusing the source text over the
  annotation's span, so the IR needs the types SWC keeps. Where SWC keeps a
  type, the lowering puts a type reference named by the original text, over
  its span. It prints as the original text; the core only skips types.
  Blanked statements (`type`, `interface`, `declare`) have no IR node, so a
  function body the core copies (an IIFE in a dynamic style) prints without
  them, where SWC keeps them.
- Flow's parser and SWC disagree on a few inputs. An annotation on a
  `for`-`in`/`of` head gets SWC's error. Flow's reading is kept for
  `q?: T` class properties, `import type * as`, `??T` and `declare` before
  a line break (SWC rejects them), and `hook` before a line break (SWC reads
  a hook; Flow an identifier, or an error, which falls back to SWC). Flow
  rejects class indexers outside `declare class`, which SWC accepts: those
  files fall back to SWC.
- Fallbacks: the default build hands SWC a Flow file the oxc front end
  rejects or does not support, and counts it only when SWC reads it
  (`flow_fallbacks()`). Such a file is emitted and checked as with SWC. An
  oxc-only build reports the error; for an unsupported construct the
  message names the missing SWC Flow parser.
- Nesting: `to_javascript` runs the pre-parse scan, runs on a stack sized
  for its input (Flow's AST is freed recursively), and the vendored parser
  and the rewrite stop with `TooDeep` when less than 1 MiB of stack is left.

### Flow results (measured)

| Corpus | Files | IR identical (types stripped) | Binding same | Whole transform same | SWC fallbacks |
| --- | --- | --- | --- | --- | --- |
| react-native sample | 935 | 932 (169 with comments keyed elsewhere) | 932 | 2,796 of 2,805 (3 option sets) | 0 |
| Babel-suite sources | 706 | 706 | 706 | 2,118 of 2,118, and 912 of 912 calls | 0 |
| Flow + StyleX files synthesized from Babel-suite sources | 700 | 698 | 698 | 2,100 of 2,100 | 0 |

- react-native: Flow's parser accepts all 935 files and oxc accepts all 935
  rewrites. The 3 files where the IR is not compared are 2 with `match` and 1
  with a Flow `interface` type SWC cannot read; SWC rejects all 3, the oxc
  front end compiles them. Comments keyed elsewhere: comments inside blanked
  types attach to the next JavaScript token instead of a type token. The
  emitter reads only comment ranges, which are identical.
- Synthesized: every source with StyleX code gets annotations, casts, type
  arguments on StyleX calls, type-only imports and exports, type
  declarations, enums, a component and a hook (`synth-flow.cjs` in the
  results note). The 2 files not compared have annotated `for`-`of` heads,
  which both front ends reject with SWC's message.
Speed (`crates/stylex-frontend-oxc/examples/flow_bench.rs --features
bench-mimalloc`, median of 10 per file, one thread pinned, the compiler's
256 MiB parser stack, warm; parse to the IR, no binding; files both parse):

| Corpus | Files | SWC Flow parser | oxc front end | through Flow's parser always | Flow's parser alone |
| --- | --- | --- | --- | --- | --- |
| react-native sample (7.0 KiB mean) | 932 | 0.092 ms | 0.337 ms | 0.444 ms | 0.300 ms |
| Babel-suite sources (0.3 KiB mean) | 706 | 0.0029 ms | 0.0033 ms | 0.0147 ms | 0.0102 ms |
| Synthesized Flow + StyleX (1.0 KiB mean) | 698 | 0.022 ms | 0.103 ms | 0.103 ms | 0.061 ms |

- The fast path (oxc on the text as it is) took 186 react-native files and
  704 Babel-suite files; none had Flow syntax. On files with Flow syntax its
  failed attempt costs little, as oxc stops at the first error.
- Flow's parser is about 3x slower than the SWC Flow parser on these files
  and dominates the Flow path. Blanking adds about 0.02 ms per react-native
  file.
- Whole compile (`examples/bench_frontends.rs`, same settings): synthesized
  Flow + StyleX files 0.347 ms against 0.250 ms with SWC (1.39x);
  react-native files, which have no StyleX and only parse, 0.451 ms against
  0.178 ms (2.53x); Babel-suite sources 0.104 ms against 0.104 ms (1.00x).
- `to_javascript` on a smaller stack than the input needs (16 MiB plus
  128 bytes per byte) allocates a stack per call, which costs about
  0.01 ms (measured on the 8 MiB main thread).

- `examples/flow_diff.rs` (IR, comment ranges, `--bind`),
  `examples/flow_transform_diff.rs` (code, map, metadata, errors, warnings)
  and `crates/stylex-frontend-oxc/examples/flow_check.rs` (Flow parse and
  oxc acceptance) reproduce these.

## Limits and early errors

oxc's parser has no recursion guard like SWC's `BoundedLexer`, and the binder
and the lowering recurse over the AST before the IR nesting check runs. Two
bounds in `crates/stylex-frontend-oxc/src/limits.rs` keep that work within the
stack:

- Before parsing, input long enough to exhaust the stack (each level of
  recursion takes at least one byte) is scanned: brackets, braces, template
  substitutions, JSX elements and the tokens the parser recurses on without a
  delimiter, lexed with the usual heuristics.
- Before binding and lowering, a walk over the AST counts statements and
  expressions on each path and stops descending past about twice the IR
  nesting budgets.

Input past either bound gets a resource-limit error. The default build hands
it to the SWC parser, which gives SWC's own answer; an oxc-only build reports
SWC's message for input past its parser stack. Below the bounds the IR nesting
check stays the exact gate, so accept and reject match SWC. The bounds shrink
when the caller leaves less than the 256 MiB stack the root crate parses on.
The pre-parse scan is conservative: in an oxc-only build, a large file whose
brackets nest deeply only in appearance (for example, thousands of literal `(`
in JSX text or strings the scan cannot classify) is rejected, where SWC
accepts it. The default build hands such a file to SWC.

Flow input runs the pre-parse scan before Flow's parser too, and the blanked
text runs both bounds again before oxc. Deep generic, parenthesized, object
and function types (200,000 levels) get the resource-limit error, as with
SWC. The scan does not count some Flow types (`??` lexes as one operator,
`renders` is a plain word); for those, Flow's parser stops with less than
1 MiB of stack left (`crates/flow-parser/src/depth.rs`), which gives the
same error (4,000,000 levels checked).

The same walk applies the early errors SWC's parser reports and oxc's parser
leaves to `oxc_semantic`, which the front end does not run
(`src/early_errors.rs`): `break`, `continue` and labels; strict-mode rules
(`with`, labeled functions, legacy octals, `eval` and `arguments`, reserved
words); `await` in modules; `let` declarations; function declarations as
statement bodies; for-in/of initializers; duplicate constructors and private
names; `"use strict"` with non-simple parameters; `yield` and `await` in
parameters; `super` outside methods; abstract members outside abstract classes.
It follows SWC where SWC departs from the specification (for example, `break`
in any labeled statement, and no checks on duplicate parameters, lexical
redeclarations or duplicate `__proto__`). A few TypeScript checks oxc's parser
makes and SWC does not are ignored, as they leave the tree unchanged.
`tests/front_end_early_errors.rs` compares both front ends on over 600 cases.

## Binder

`crates/stylex-frontend-oxc/src/bind` gives every IR identifier and scoped
node the context SWC's `resolver` (`swc_ecma_transforms_base` 51.0.1) would
give it. `resolver.rs` and `hoister.rs` replay SWC's lexical walk over the oxc
AST, and the lowering reads the result per node.

SWC's resolver ends with a TypeScript namespace pass when the walk found a
merged namespace, a string-named module, an export by specifier inside a
namespace, or an `import x = ...` next to a namespace. The pass finds members
exported from another body of a merged namespace, exported names seen from
nested bodies, and the value an alias with no value meaning falls back to.
The binder collects the facts SWC collects for it (`NamespaceLookupState`:
merges, each scope's enclosing namespace, alias fallbacks, and whether erased
type syntax holds `infer` or a function), and `namespace.rs`, a port of SWC's
`resolver/typescript.rs`, runs the same pass on the lowered IR
(`Binder::complete_namespaces`). It runs on the IR because SWC builds its
declaration graph there (`swc_ecma_utils::ts_bindings`, linked by every
build). The pass compares contexts only for equality and treats only the
empty and unresolved contexts specially, so the binder's contexts give SWC's
partition. The default build no longer hands such modules to SWC's resolver,
and the oxc-only build no longer refuses them.

Checked by `tests/namespaces.rs` (41 files: nested and merged namespaces,
exported members, `import x = N.y` and `export import`, `declare module "x"`,
`declare global`, merges with enums, classes and functions, type-only uses,
shadowing by parameters, type parameters and `infer` names, JSX) and
`frontend_diff --bind` through the transform. Without the pass, 36 of the 41
files bind differently from SWC.

## Emission

The emitter edits the authored text; it never reprints untouched code.

- The transform keeps an emit log (`EmitLog`, crates/stylex-transform): the
  authored expressions it replaced (original span, and the address of the
  slot holding the new node), the expressions it changed in place (span),
  and the JSX opening elements whose attributes it rewrote (span).
- For each changed statement or module item that holds logged nodes, the
  planner finds their compiled counterparts, puts them into a copy of the
  authored item, and checks the copy equals the compiled item. If it does,
  the item's edits are only those nodes (`src/utils/source_guided.rs`);
  nothing else in it is printed. This adapts oj_stylex's splice emission
  (edits planned at the rewritten nodes) to a core that rewrites an AST:
  the equality check, not the log, is what makes it safe. Any other change
  goes through the general typed planner, as before.
- Statement boundaries: a statement whose new text starts with `(`, `[`, a
  template, a regex or a sign gets a `;` after the nearest surviving
  statement before it when that one could continue (also through unbraced
  `if`, loop and label bodies, and past removed statements).
- The source map is built only for `sourceMaps` or an input map.
- Output check: the whole output is reparsed and compared with the compiled
  module when some change went through the general planner (an item the log
  does not explain, or an inserted item other than a generated import or
  `const`). `__verifyOutput` (`true`/`false`) or `STYLEX_VERIFY_OUTPUT`
  (`1`, `0`, `auto`) override that; the test scripts set `1`, so the parity
  suite and the Node suites always check. `__guidedEmit: false` (or
  `STYLEX_GUIDED_EMIT=0`) sends every change through the general planner.

## Parity gates

1. Differential IR test (`examples/frontend_diff.rs`): parse with both, compare
   the IR dump (spans, raw text, comments). Target: identical on the corpus.
2. Binding: same equivalence classes as SWC's resolver (A2).
3. Cross-parse: oxc reparses SWC output and the reverse.
4. Native output: replay every transform call the Babel suite makes, through
   both front ends, and compare code, map, metadata and diagnostics bytes.
5. Jest outcomes of the Babel suite and the Rust and Node suites, per front end.

## Selection

- Runtime: the public option `parser: "swc" | "oxc"` (`__frontEnd` is the
  older internal spelling), else env `STYLEX_PARSER` (or `STYLEX_FRONT_END`),
  else SWC when it is built, else oxc. An unknown name or a front end the
  build does not include is an error. `parsers()` (Node) and
  `available_parsers()` (Rust) list the built front ends, default first. The
  N-API addon and the Babel adapter pass options through, so the Babel parity
  suite runs against either front end with no harness change. See the README's
  Parsers section.
- The selection is thread-local for the duration of one transform, restored on
  unwind, so a nested transform from a host callback uses its own.
- Cargo features `frontend-swc` and `frontend-oxc`, both default. See Builds.

## Builds (stage A3)

`--no-default-features --features frontend-oxc` builds the compiler with the
oxc front end only. It links the IR crates (`swc_common`, `swc_atoms`,
`swc_ecma_ast`, `swc_ecma_visit`, `swc_ecma_utils`, and `swc_sourcemap` for
source maps) and no SWC parser, codegen, transform, minifier or
`swc_compiler_base`.

How:

- `crates/stylex-swc-core` is what the workspace calls `swc_core`. It
  re-exports the IR crates under `swc_core`'s paths, so the core's
  `swc_core::ecma::ast` imports are unchanged. The real `swc_core` turns on
  `swc_ecma_transforms_base`, and with it the SWC parser, for any `ecma_*`
  feature; here only the library features (`ecma_parser`, `ecma_codegen`,
  `ecma_transforms*`) pull it in.
- The core crates ask for IR features only. Their residual library uses:
  - code frames (`stylex-diagnostics`) reparse the module and print modules,
    and value serialization (`stylex-state`) prints. Both go through
    `stylex_utils::front_end::FrontEndHooks` when hooks are installed, else
    through SWC with the crate's `swc` feature. An oxc-only build installs the
    oxc hooks. The reparse strips TypeScript with `StripTypes`, an IR visitor
    that finds the same expressions as SWC's `strip` on the corpora (test
    `strip_types_finds_what_swc_strip_finds`); it does not lower enums or
    namespaces, so it finds `E.A` where SWC's inlining finds nothing;
  - the property-key reserved-word check is a word list (SWC's parser
    `Context::is_reserved_word` with `verify`);
  - `syntax_for_file` (`stylex-utils`) and the test pass `into_pass`
    (`stylex-transform`, SWC's resolver) sit behind the crates' `swc`
    features.
- The root: SWC parsing, the Flow fallback, the resolver, codegen and the
  emitter's SWC reparse are behind `frontend-swc`. Parsing happens inside the
  transform's `GLOBALS` with its marks, so the oxc front end binds as it
  lowers (`stylex_frontend_oxc::parse_module(.., bind)`), TypeScript
  namespaces included (see Binder), so no module goes to SWC's resolver.
- Addon sizes: see Results.
- Printing in the oxc-only build goes through the oxc printer
  (`stylex_frontend_oxc::print`): the emitter's generated nodes (a node it
  cannot print is an error, as there is no SWC codegen to fall back to),
  `normalize_js` (no comments), code-frame quotes and value serialization
  (SWC's `Config::default()` layout; serialization is not minified). The
  default build keeps SWC's codegen for `normalize_js`, code frames and
  serialization, and prints generated nodes with the oxc printer only when
  oxc is the selected front end.
- Flow: the oxc-only build reads Flow with Flow's parser (`crates/flow-parser`
  and `crates/flow-data-structure-wrapper`, vendored from facebook/flow; see
  `crates/PROVENANCE.md`), which both builds link.
- Binding check through the real lowering: `examples/frontend_diff.rs
  --bind` binds each file as a transform does with each front end and
  compares the context partitions of every identifier and scoped node.

