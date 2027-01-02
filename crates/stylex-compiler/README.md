# StyleX compiler

Both hosts depend on this crate. The [Node adapter](../../packages/@stylexjs/oxc-plugin)
passes source text from its JavaScript and Babel entry points. The [Next.js SWC
adapter](../../packages/@stylexjs/swc-next-plugin) prints the current SWC program,
compiles that source, and maps the transformed program back to the host’s spans.
The core uses OXC for its internal syntax tree in both cases.

## Where a transform lives

- [transform.rs](src/transform.rs) dispatches declarations in source order,
  then visits expressions, calls and JSX with the compiled bindings available.
- [api/](src/api) contains the API visitors. Start with
  [create](src/api/create/mod.rs), [defineVars](src/api/vars/define_vars.rs),
  [createTheme](src/api/vars/create_theme.rs) or [props](src/api/props/mod.rs).
  The props visitor delegates argument resolution, JSX, runtime fallback and
  output to separate helpers. Shared API argument and binding helpers live in
  [api/mod.rs](src/api/mod.rs).
- [imports/](src/imports) collects bindings and writes, resolves aliases and
  shadowed names, and generates unique identifiers.
- [eval/](src/eval) evaluates expressions. Its [StyleX dispatch](src/eval/stylex.rs)
  selects the helper calls supported by each visitor. JavaScript calls,
  operators, members, identifiers and host callbacks have separate modules.
- [css.rs](src/css.rs) builds rules using the CSS crates under [core](../core).
  [emit.rs](src/emit.rs) applies edits, tracks references and emits the output.
- [host.rs](src/host.rs) exposes the transform and diagnostics to both adapters.
  Node-API, worker threads, the binary cache and SWC-specific types stay in the
  corresponding packages.

## Development

Run `cargo fmt --all -- --check` from the repository root. To run the native
compiler, conformance and Babel comparison suites, build and test
`@stylexjs/oxc-plugin`. Build `@stylexjs/swc-next-plugin` and run its tests with
`--compare-oxc` to compare the generated rules in Next.js. Regenerate the
third-party notices for both packages with `node tools/rust/licenses.cjs` after
changing the Cargo dependency graph.
