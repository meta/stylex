# The compiler on oxc

The compiler parses with oxc, runs its core on oxc's arena AST, and splices
the code it changed into the authored text. SWC was removed: no SWC parser,
resolver, codegen, transform or AST crate is linked. `swc_malloc` remains as
the Node addon's allocator only.

## Results

Measured on Linux x86_64, Rust 1.99.1, release build, single thread, warm.

- Parity: the Babel plugin suite on the addon passes 1010 tests and 891/891
  snapshots, with the output check forced (`STYLEX_VERIFY_OUTPUT=1`) and in
  the default mode. The 912 transform calls the suite makes give byte-identical
  code, maps, metadata and errors to the SWC build's. Node suites 240/240.
- Corpora (`agentcloud` 3,499 files, `apps500` 500, Babel-suite sources
  583): code and rules identical to the SWC build for every file both
  compile; the same files fail, except one Babel-suite source the SWC Flow
  parser refused (`import type * as stylex`), which now compiles.
- Speed (`examples/bench_frontends.rs --features bench-mimalloc`, median of 10
  per file, files every engine compiles):

  | Corpus | SWC build, SWC | SWC build, oxc + lowering | this build |
  | --- | --- | --- | --- |
  | agentcloud (3,480 files) | 0.887 ms/file | 0.847 | 0.675 |
  | apps500 (354 files) | 0.986 ms/file | 0.927 | 0.734 |

  Per pass on apps500: parse (and lowering) 85 ms before, 36 ms now; core 164
  ms, now 138; emit 47 ms, then 64 (it reparsed the authored text for the
  splice planner; it now copies the program before the core instead).
- React Native Flow sample (935 files, 3 option sets): 2,796 transforms give
  the SWC build's output and metadata, 9 fail only with SWC (3 files), none
  fail only here. Mostly files without StyleX, so the cost is parsing: 0.333
  ms/file against 0.150 with SWC's Flow parser (Flow's parser is slower).
- www Flow sample (3,000 files importing StyleX, seeded random from 217,893;
  www's options, `prod`, `dev` and `jest` sets): against Babel with Flow's
  hermes parser, code (reprinted the same way) and metadata agree on 2,997
  (`prod`) and 2,995 (`dev`, `jest`) files, and no file fails. The rest are
  core differences the SWC build shares (a `defaultMarker()` spread, unused
  namespaces Babel keeps) and injections placed after type declarations
  between two removed `create()` calls. A further 19,992 files (`dev`):
  19,936 agree, 2 fail (an unprefixed `var(name)`, refused on purpose).
- Addon (release, stripped, `--features node`, Linux x86_64): 15,411,744
  bytes, against 18,689,752 for the SWC build.

## Pipeline

`src/utils/transform/mod.rs` (`transform_on_stack`), per file:

1. Options are checked (`parser` must be `oxc`, see Selection) and the file's
   grammar comes from its name: `.tsx` is TSX, `.ts`/`.mts`/`.cts`
   TypeScript, anything else JavaScript with JSX (`Dialect::Flow`).
   Validation, Babel's defaults and the core's parameters are prepared once
   per options object (`prepared.rs`, a per-thread cache keyed by the options
   without the per-file keys the integrations set; option data nested deeper
   than 64 levels is prepared on the large stack for every file instead), and
   environment variables are read once per process.
2. The pre-parse gate (`gate.rs`) returns a file as it is, unparsed, when its
   text holds no import source, `sx` name or runtime path the options name
   (`stylex` covers every built-in one) and no escape or character reference
   that could spell one. Such a file reports no grammar error (the bundler
   that parses it does); option errors are reported as before. The direct
   Node API (`index.js` `transformSync`) parses every file, as Babel does, by
   passing `__preParseGate: false`; through the Babel plugin Babel has parsed
   the file already, and Rust callers get the gate unless they pass that
   option. Otherwise
   `stylex_frontend_oxc::parse_program` parses into the thread's arena with
   the compiler's checks (see Parsing), then `src/utils/nesting.rs` applies
   the nesting budgets.
3. A conservative no-change proof (`fast_path.rs`) returns the source as is
   when nothing in the file can concern StyleX.
4. `bind::Bindings` computes binding contexts and `bind::write_contexts`
   stores them in the identifiers' and scopes' semantic-id cells, where the
   core reads them.
5. The core (`crates/stylex-transform`, oxc `VisitMut` passes) rewrites the
   program in place and logs its rewrites (`EmitLog`). A copy of the bound
   program taken just before (`clone_keep`, contexts and node ids kept) is the
   authored program the emitter and error frames read.
6. `src/utils/transform/edits.rs` turns the log into splice-emitter edits and
   `stylex_frontend_oxc::emit` applies them to the authored text, with a source
   map when asked.

Flow input that goes through Flow's parser is parsed from rewritten text,
but every span is an original offset by the time the core runs, so edits
splice into the original source (see Parsing).

## Stack

The recursive passes (parsing, binding, the core, emission, freeing the
program) run with 256 MiB of stack left at least (the deepest input the
parser accepts). On a thread with less room, `crates/stylex-stack` maps a
512 MiB stack once and keeps it for the thread's later transforms; the pages
below its top 1 MiB are returned to the system after each run. That is on
Unix targets where psm can switch stacks (not OpenBSD); elsewhere `stacker`
maps a fresh stack for every transform, as before. The Node addon's compiler
thread has 512 MiB of its own, so nothing is mapped there.

Before the switch, on the caller's thread: the `parser` option check, and,
when at least 1 MiB is left, the options cache (option data at most 64 levels
deep) and the pre-parse gate. A file the gate passes over returns from there;
host data lent to the transform (resolver, environment, `env` values) is
still freed on the large stack.

Every stack check (`limits.rs`, the binder, the Flow rewrite, Flow's parser,
the evaluator) measures the room left with `stylex_stack::remaining_stack`,
because `stacker`'s own measure is wrong on a stack it did not map.

## Arena and compiler callbacks

Each thread keeps one arena (`Rc<Allocator>`) and resets it before each file
(`with_arena`), so a file allocates no fresh chunks once the arena has grown.
A transform nested in another (a host callback that compiles a file) gets a
fresh arena.

Compiler callbacks are arrows the code under compilation passes to host
functions. The host may keep them and call them after the transform returns,
as the Babel plugin allows, so they must keep the arena they borrow alive.
`stylex_state::callback_scope`:

- `with_callback_scope(&arena, |allocator, scope| ..)` runs the transform
  under a lifetime the closure cannot name (`for<'a>`). Only the arena's
  memory and `'static` data can be borrowed for it.
- `scope.register(callback)` gives the host a `'static` function holding the
  callback and a clone of the arena's `Rc` (the one lifetime erasure, with its
  safety argument next to it). The function stays callable until JavaScript
  drops it; the last holder frees the arena.
- Invariant: the arena is never reset or dropped while a function holds it
  (`with_arena` resets only through `Rc::get_mut`, which fails while a clone is
  alive), and the transform does not touch the program after it returns. An
  arena a function holds is left to it; the next transform gets a fresh one.

## Parsing

`parse_program` reports what the compiler's SWC parser reported, so the same
inputs are accepted and refused:

- Before parsing, long input is scanned for nesting the stack cannot hold
  (`limits.rs`); input past the walk's bounds but within the parser's is still
  parsed so the caller can report which budget it exceeds.
- Early errors oxc leaves to `oxc_semantic`, which does not run
  (`early_errors.rs`), following SWC where SWC departs from the
  specification. oxc checks SWC did not make, which leave the tree unchanged,
  are ignored. `tests/front_end_early_errors.rs` checks over 600 cases against
  verdicts recorded from the SWC front end.
- The nesting budgets SWC's front end enforced (`src/utils/nesting.rs`):
  statement depth 8192, recursive expression and delimiter depth 1024, and
  combined complexity 2048, with SWC's message
  (`compiler statement/block nesting exceeds 8192`, ...).
- A raw `>` or `}` in JSX text, which Babel 7 reads as text, is parsed as a
  text character of the same width and restored from the source.
- oxc reports any error in a file whose first comment says `@flow` as "Flow
  is not supported". The file is parsed again with the pragma spelled
  otherwise, for the real error (and the raw characters above).
- Flow (`.js` files): oxc first reads the file as it is. Two guards send
  it to Flow's parser instead: call or constructor type arguments (`f<T>(x)`,
  `new C<T>`, which JavaScript reads as comparisons) and `component` or
  `declare` before a line break at a statement start. Flow's parser
  (vendored in `crates/flow-parser`) then reads the file and
  `flow::to_javascript` blanks its Flow-only syntax. oxc parses the rest,
  and `flow_ast::apply` puts back, after binding, what the AST can carry:
  original offsets, SWC's spans, type-only imports, enums, comments the
  blanking hid, and every annotation, return type, type parameter, type
  argument and cast as an opaque type named by its original text. A `match`
  becomes a call of the unbound `%match` the core cannot evaluate. If Flow's
  parser rejects the file, oxc's error (or the guard's) is the file's error.
  - `match` cases become arrow parameters: bindings as names, constants
    and `|` alternatives (which bind nothing) as defaults of empty object
    patterns, an `as` over a pattern that binds and refers to nothing as
    its binding alone. Parentheses around a pattern in a pattern list go.
    Patterns Babel rejects (duplicate names, bindings inside `|`, `as`
    directly on a binding, `-0`, `var`) fail with Babel's messages. Other
    `as` and instance patterns nested in another pattern, and statement
    cases without a block, are unsupported.
  - A loop head's binding may carry an annotation (`for (const x: T of
    y)`), as Flow's parser and Babel read it.
  - The core keeps the `;`s the blanking left as statement guards.
  - The emitter never reprints an authored node over Flow syntax the AST
    does not carry (type declarations, enum representation types,
    components, hooks, `this` parameters, class heritage types): the
    transform fails instead. A copied `match` fails too. A JSX element
    whose attributes change is checked only over the attributes it may
    reprint.
  - Blanked declarations are not statements in the AST. Statements the
    compiler generates in place of removed ones go where those were,
    before the next blanked declaration; statements added before the
    first statement go before leading declarations, as Babel inserts them.
  - A code frame's reparse (the `file:line` of debug data, error frames)
    reads Flow input through the front end too
    (`stylex_utils::front_end::parse_flow`), with original offsets.
  - Flow output is checked by reading it the same way.

## Binder

`crates/stylex-frontend-oxc/src/bind` gives every identifier and scoped node
the context SWC's `resolver` (`swc_ecma_transforms_base` 51.0.1) would give
it, as plain numbers (`Ctxt`: `EMPTY`, `UNRESOLVED`, `TOP_LEVEL`, then one per
scope). `resolver.rs` and `hoister.rs` replay SWC's lexical walk over the oxc
AST, and `namespace.rs` ports SWC's TypeScript namespace pass. The partitions
were checked against SWC's resolver while SWC was linked; those partitions are
now goldens (`tests/goldens/binder`, 81 cases, `tests/binder.rs` and
`tests/namespaces.rs`).

## Emission

The emitter edits the authored text and never reprints code the core did not
change.

- The core logs the authored expressions it replaced (a tag in the new node's
  id, taken over by a reference hoisted into the same slot), the expressions
  and JSX opening elements it changed in place, the nodes it changed in ways
  the log does not describe (`touched`), and inline-atom rewrites
  (`unlogged`).
- A statement whose logged nodes, swapped into a copy of the authored
  statement, give the compiled statement is explained: its edits are those
  nodes (`ReplaceExpr`, `ReplaceJsxOpening`).
- Inline-atom rewrites outside every logged node are planned from the
  statement down (statement, declaration, function body, expression), as the
  earlier general planner did.
- Anything else is printed whole in its place. Inserted statements,
  removed statements and rewritten alias import sources are `InsertItems`,
  `RemoveItem` and `ReplaceText`.
- Output check: the output is reparsed and compared with the compiled program
  when some statement was not explained, or always with `__verifyOutput:
  true` or `STYLEX_VERIFY_OUTPUT=1` (`0` never, `auto` the default policy).
  The test scripts set `1`.

## Selection

`parser` (or the older `__frontEnd`) accepts only `"oxc"`, the default.
`"swc"`, as the option or as `STYLEX_PARSER`/`STYLEX_FRONT_END`, fails with
an error that says the SWC front end was removed; any other name is an error.
`parsers()` (Node) and `available_parsers()` (Rust) return `["oxc"]`.
`STYLEX_NATIVE_PARSERS` (the addon build) accepts only `oxc`.

## Tests that recorded SWC

Tests that compared with SWC at run time now compare with what SWC gave when
they were written: binder partitions, code frames (`tests/goldens/frames`, 18
cases of `swc_common`'s emitter layout), early-error verdicts
(`tests/support/early_errors_swc_verdicts.txt`) and the 912 transform calls of
the Babel suite.
