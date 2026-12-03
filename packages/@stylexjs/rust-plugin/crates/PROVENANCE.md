# Vendored StyleX core crates

The StyleX compiler core from
[stylex-swc-plugin](https://github.com/Dwlad90/stylex-swc-plugin) (MIT; see
`LICENSE` and `NOTICE.md`), vendored at tag `0.19.2`, commit `6e7d3983`:

- repository archive (`git archive 6e7d3983`) sha256
  `8836aea57dfd4cee147df404753883a760422e628dc15df243fe89bb0dc5e1a5`
- 21-crate core subset archive sha256
  `f6d2d895a6360dff661926bc558a1d9035710c095386331725de164646d6a8e3`

Per-crate upstream git tree ids:

```
aa40421ccfb22fc832656110fb3d16bdaa6fbcf9 crates/postcss-value-parser
0193f86f7703fa8e7b0d0a24410034aa8add38a1 crates/stylex-ast
c719579e6281eaead18392dcac364c014392a6b2 crates/stylex-atoms
90d22a248e84d817874e9c319fd744e31850ad99 crates/stylex-constants
f8ff06c6579341dd8243b6c4e0d73aadeabf5556 crates/stylex-css-parser
da98d690ee160b4297286f2662f8a00e15b3ff00 crates/stylex-css
159239cec918c0d64336143f31159026771cf7bb crates/stylex-diagnostics
674005e71b6a7964c6ccc6d9a66e43ac93d60ae5 crates/stylex-enums
e15b924b54733f6f87e50e430a93bee340e8d22f crates/stylex-evaluator
3b16cb4df9f8794d7aab204c72028a6384a5b38a crates/stylex-js
48b9c59d722e81753f9cb6bb5e1babf3f581cc35 crates/stylex-macros
0d779b8461cc9ec24f130e74d105f6b43242349d crates/stylex-nested-config
6fd9b84cfb11de10af7c8e3562badd545903f192 crates/stylex-path-resolver
787c23cc19d566921080fe012e577dc5751832c2 crates/stylex-regex
6c33d2a9cdfc7bf81c53a92f7d71930cce45dbd9 crates/stylex-state-index
3f653b6ce199ecdf8dbcc28430af8bcf0101f42a crates/stylex-state
a722f63724ca83ada81c288a5c780d845ca98647 crates/stylex-structures
fb7cf2d616969dd5d1f4f49fc89af090c4ffffb5 crates/stylex-styleq
83fcfeb07d0f1aaaf01c6054594719a629878ef1 crates/stylex-transform
67fd65603219b1c419170752838c4aea241c4bb0 crates/stylex-types
4db9a5ed34b82852736c8a123a1ac23f8026dc93 crates/stylex-utils
```

## Vendoring

- Copied: each crate's `src/`, `Cargo.toml` and license files, and
  `stylex-path-resolver/fixtures` byte-identical to `0.19.2` (codeload archive
  sha256 `cf4f84b6a32cfcdf4657cc0d9b831c7577cf401f15f05db9624822e3be02affa`;
  `../.gitignore` re-includes its `node_modules`, `dist` and `lib`).
- Left out: upstream benches, integration-test directories, docs and JS tooling,
  and the `[[bench]]`/`[[test]]` tables naming them. The `tests/` directories in
  `stylex-css`, `stylex-css-parser` and `stylex-evaluator` are ours.
- Removed: the `stylex-css-parser` value-type and property parsers (colours,
  transforms, shapes, shadows and the like) and their tests. The compiler calls
  only its media-query parser, which needs `length`, `calc` and `common_types`.
- Workspace package, dependency and lint tables are copied from upstream into
  `../Cargo.toml`, with upstream's `rust-version` 1.97.
- `rustfmt.toml` carries upstream's stable formatting options;
  `stylex-state/package.json` keeps the package name upstream's tests read.
- `scripts/test.cjs` runs the unit tests under `cargo test` with a 16 MiB
  `RUST_MIN_STACK` (upstream uses nextest); CI runs them through that script.
- Comments in the vendored crates were condensed; code is unchanged (verified
  token-for-token).

## Ported numerical code

`stylex-js/src/fdlibm_pow.rs` ports `pow` from V8 10.0.139
`src/base/ieee754.cc` (`base::ieee754::pow`, sha256
`dacccc68ee2342339936bb3ca28b84e4ec09ae670da84109bc7db00f37965794`), itself
adapted from fdlibm `e_pow.c`. V8 12.4 (Node 22) runs the same code as
`ieee754::legacy::pow`. Its `scalbn` follows musl's. The file keeps Sun's
fdlibm notice and V8's copyright line. `pow_fused` is the same function with
the fused multiply-adds GCC forms under `-ffp-contract=fast`, checked against
that build on 200,000 inputs. `stylex-js/src/exact_pow.rs` is original.

## Behaviour changes

Each keeps the Babel plugin's output and diagnostics where upstream differed.

Evaluator (`stylex-evaluator`, `stylex-js`)
- The Boa engine is removed; a native evaluator folds what the Babel plugin
  folds, with JavaScript semantics for host-provided sparse arrays, `==`/`!=`,
  spread in hole-free arrays and pure-builtin arguments, optional member reads,
  later-called local functions and reference equality.
- Source-literal holes refuse at their first offending element with Babel's
  unlocated fault (member calls keep Babel's CallExpression refusal); a hole
  Babel never reaches, inside an approved spread or call operand, may be named
  instead of Babel's spread or call refusal.
- Reads before declaration, builtin method values, arrow-function property
  reads and optional calls are refused.
- Allocation, length and recursion budgets refuse with typed reasons.
- Results reach the transform through one fallible boundary
  (`materialize_result`).
- Results are memoized per evaluation, keyed on the base context only;
  host reads and calls are never cached.
- Known limitation: a Rust caller that writes bindings through `StateManager`
  or `FunctionMap` directly, or shares a budget across state owners, can read a
  stale memoized value; `transformSync` and the Babel adapter cannot.

Host boundary (`stylex-structures`, `stylex-state`)
- `env` values and callbacks are live host values, read and called in Babel's
  order; their failures keep their cause.
- Host-run callback effects are journaled per evaluation scope and replayed in
  order.
- `ImportResolver` resolves theme imports, names files and rewrites aliased
  imports; `DebugFileNamer` serves `debugFilePath`.

Module resolution and paths (`stylex-state`, `stylex-path-resolver`)
- All options default as in the Babel plugin
  (`src/utils/transform/core_options.rs`); no `unstable_moduleResolution`
  means no resolution.
- `commonJS` resolves relative imports natively and asks the host otherwise; a
  manifest without `name` gives `undefined:`.
- `experimental_crossFileParsing` resolves as `commonJS` (upstream refused it;
  `cross_file_parsing_is_refused` became `cross_file_parsing_resolves_as_common_js`).
- A file outside any package resolves against its own directory; package
  lookups start at the resolution root.
- Missing imports are left unresolved instead of panicking.

Transform and output (`stylex-transform`, `stylex-state`, `stylex-css`)
- Rule metadata is reported per `add_style` call, in order, duplicates kept.
- Injected imports and helper names follow Babel's merge and naming order.
- Call and JSX-spread sites are distinguished by span.
- Writes through known aliases and callbacks mark an object as mutated.
- Compiled objects keep required `null` keys and Babel's key order; unused reset
  keys are pruned in dev as in prod.
- `defineVars`, `createTheme` and the nested forms read their arguments as data.
- With `test: true`, `createTheme` emits only the test label class.
- Debug labels (`$$css`, `data-style-src`) are `path.relative` from the root or
  package with the platform separator, and the compiled file's line; upstream's
  `/`-joined labels, last-two-segment fallback and input-source-map path (and
  their unit tests) are replaced.

Diagnostics (`stylex-diagnostics`, `stylex-macros`)
- Errors carry Babel's message and the span of the node Babel reports; the host
  renders the frame.

Manifests
- At vendoring: SWC core 81 / parser 45; `boa_engine` removed; added
  `icu_collator`, `smallvec`, `stacker`, `xxhash-rust`. The crates have since
  moved from SWC to oxc (through `stylex-oxc-ast`); the only SWC crate left in
  the graph is `swc_malloc`.

## Performance-only changes

These change no output.

- `stylex-state`: rule registration builds `_inject2(...)` statements and hashes
  placement keys only under runtime injection; rule metadata is derived on first
  read.
- `stylex-state`, `stylex-transform`: the producer dispatch copies declarators
  only where needed and computes each call's key once for all lookups.
- `stylex-state`: top-level expression recording skips array literals and
  object literals that cannot equal a compiled `create`.
- `stylex-css`: relational-selector and compound-pseudo priority scans run only
  on keys that can match; default priorities are one map lookup; lowercase CSS
  keywords skip the value parser.
- `stylex-css-parser`: `validate_media_query` keeps a bounded per-thread memo.
- `stylex-ast`, `stylex-utils`, `stylex-transform`: string and number formatting
  (`convert_string_to_prop_name`, `write_js_number`, `dashify`, `to_radix`,
  class names, `transform_value`, `createTheme` variables) avoids the formatter
  and re-encoding.
- `stylex-transform`: `stylex_create_set` sizes its maps up front.

# Vendored Flow parser crates

`flow-parser` and `flow-data-structure-wrapper` are Flow's Rust parser from
[facebook/flow](https://github.com/facebook/flow) (MIT; see each crate's
`LICENSE` and `NOTICE.md`), `rust_port/crates/flow_parser` and
`rust_port/crates/flow_data_structure_wrapper` at commit
`55c4b600e47edaac4fc8ed087bbaea599f3c77ec`. The oxc front end uses them to
read Flow before it blanks Flow-only syntax
(`stylex-frontend-oxc/src/flow.rs`).

- `flow_parser/src`, every file sorted and hashed (`sha256sum` of the
  `sha256sum` list): `9820d745aab9945ee3b52060c68e8728bb93ba63a55529468a6512e7fbab51d4`
- `flow_data_structure_wrapper/src/smol_str.rs` sha256
  `92c6e7ee3f9b3fb16f91f076265d0decdb19af8e031f0ac5d2b987e900e4cc7f`

Changes:

- Left out of `flow-parser`: the ESTree translator (`estree_translator.rs`),
  the polymorphic AST mapper and its test, `parse_to_json`, the `parse_test262`
  binary, and the tests that need Buck resources or the translator
  (`assertion_loc_test.rs`, `parser_integration_tests.rs`). So the crate does
  not depend on `serde_json` or `buck-resources`.
- `flow-data-structure-wrapper` keeps only `smol_str.rs`, the one module the
  parser uses, so it does not depend on `im`, `rpds` or `parking_lot`.
- The never type `!` (nightly only) is spelled `std::convert::Infallible` in
  `ast_visitor.rs` and `comment_attachment.rs`, so the crates build on stable
  Rust.
- Two imports only `parse_to_json` used are removed from `main_parser.rs`.
- Trailing white space is removed from two doc comments (`ast.rs`,
  `parser_env.rs`).
- A stack guard: `src/depth.rs` (new) and one call to it in `with_loc`
  (`parser_common.rs`). The parser recurses without a bound, so input such as
  4,000,000 `?` in a type overflowed the stack and aborted the process. Now,
  with less than 1 MiB of stack left, parsing unwinds with a `DepthExceeded`
  payload (`resume_unwind`, so no panic message), and the oxc front end
  reports the resource-limit error. The room left is measured with
  `stylex_stack::remaining_stack` (`crates/stylex-stack`), which also knows
  the stacks the compiler keeps per thread.
- The stack guard also covers recursion that does not pass through
  `with_loc`: member and call chains (`call_cover`, `member_cover`,
  `assert_operator_cover`), parenthesized types (`function_or_group`),
  `typeof` arguments (`typeof_arg`) and `match` patterns (`subpattern`),
  blocks (`block`), and helpers that follow chains built in loops
  (`member_expressions_are_equal` and `normalize_object` in `jsx_parser.rs`,
  `computed_key_expression_of_type_reference`, six helpers in
  `ast_utils.rs`, and the trailing comment remover's `map_binary`,
  `map_logical`, `map_member` and `map_generic_identifier_type` in
  `comment_attachment.rs`). It also covers the drop of the AST. Operator chains are built in
  a loop, so the parse's checks do not bound how deep the tree is, and the
  drop recursed once per level: `Drop` for `Expression`, `Statement` and
  `Type` (`ast.rs`) moves the rest of the drop to a fresh stack when less
  than 256 KiB is left (`depth::drop_node`), and so does `Drop` for the two
  `Qualified` names (`a.b.c` in types and `typeof`), for
  `jsx::MemberExpression` (`<a.b.c>`) and for `match_pattern::MemberPattern`
  (`case a.b.c`), also built in loops (`depth::drop_field`).
- The manifests are written for this workspace (`serde` from the workspace,
  `stylex_stack` by path).
- Speed changes for the oxc front end, each with the same results. Checked
  with the front end's `flow_digest` example (rewrite, parsed program and
  applied facts per file, compared with the build before the changes) on
  27,699 sampled files: 22,987 www files, 935 React Native files, 684 Babel
  test sources and the 3,093 Flow parser test fixtures. `speed_change_tests.rs`
  (new) compares tokens, errors, comments and nodes on inputs that reach each
  changed path with digests recorded before the changes.
  - `flow_lexer.rs`: identifier characters are read through a 256-entry
    table (`ASCII_ID_CONTINUE`), and `token` and `type_token` skip the ASCII
    spaces, tabs and line feeds before a token in one loop
    (`skip_ascii_blanks`) instead of one `Whitespace` or
    `LineTerminatorSequence` token at a time. The keyword tables are one
    `match` on the identifier packed into a `u128` (`keyword_table!`)
    instead of a string comparison per keyword. JSX text, JSX attribute
    strings and template parts take each run of plain characters at once
    instead of one character per loop, and line and block comments skip to
    the next byte that matters (`memchr`, a new dependency).
  - `ParseOptions::attach_comments` (new, on by default as upstream): off,
    `peek::comments`, `has_eaten_comments`, `eat::trailing_comments`,
    `comments_until_next_line`, `program_comments` and the comma lookahead
    for trailing comments return nothing, so nodes carry no comments and no
    trailing-comment removal rewrites them. `Program::all_comments` still
    lists every comment. The front end reads only `all_comments`.
  - `expression_parser::add_comments` returns the expression as it is when
    there are no comments to add, rather than rebuilding an equal node, and
    `ast_utils::mk_comments_with_internal_opt` allocates nothing when all
    three lists are empty. The `mk_comments*` call sites pass
    `ast_utils::arc_opt(list)` (`None` for an empty list) instead of
    `Some(list.into())`, which allocated an empty `Arc` the functions read as
    no comments.
  - `declaration_parser.rs` and `parser_env.rs` use `hashbrown::HashSet`
    (its default hasher) for parameter names, labels and private names,
    which are only inserted and looked up, never iterated.

  Code is otherwise unchanged.
