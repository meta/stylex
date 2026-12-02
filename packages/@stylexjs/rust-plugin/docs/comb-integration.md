# comb integration

`comb-integration.patch` adds a `stylex-rust` cargo feature to comb's StyleX plugin
(facebookexperimental/cometjs `packages/comb/crates/comb_plugin_stylex`, against
`c605c112`). With it, comb compiles StyleX modules with this compiler
(`stylex_swc_plugin::transform_source_with_resolver`) on the oxc front end instead of
`oj_stylex`. `oj_stylex` stays the default, and its `assemble` still writes the stylesheet.
A second feature, `stylex-rust-oxc`, does the same with this compiler's oxc-only build
(`default-features = false, features = ["frontend-oxc"]`), which links no SWC parser,
resolver, codegen or transforms.

## What maps

- Options. The plugin's babel-plugin options (with `@stylexjs/unplugin`'s defaults, paths
  joined to the app root, `dev` from the build) go to this compiler as they are, plus
  `sourceMaps` and `__frontEnd`. `__frontEnd` is `oxc` unless the plugin's compiler options set
  it to `"swc"` (refused in the oxc-only build). The plugin takes it out of the options
  `oj_stylex` sees, since `oj_stylex` refuses unknown options.
- Module resolution. comb compiles in a virtual namespace (`/r0/…/r31/<module id>`) and reads
  files through an `FsProvider`. The feature implements `ImportResolver` with `oj_stylex`'s
  resolution over that provider (`import_path_resolver`, `canonical_file_path`,
  `rewritten_import_source`), so both compilers name theme files the same way and read the
  same declared inputs. This compiler first tries relative and absolute candidates on the real
  disk; no namespace path exists there, so every import reaches the provider.
- Rules. `RuleEntry` maps field for field to `StylexRule`.
- Source maps. The map keeps its mappings and drops `sourcesContent`, as `oj_stylex`'s
  `MapMode::Mappings` does. comb then names the module id as the map's source.
- Errors. Transform errors, `errors` entries and panics become the module's compile error.
- "Nothing for StyleX". A module whose code is unchanged and has no rules returns `None`, as
  `oj_stylex`'s `modified || !rules.is_empty()` does.

What does not map:

- `oj_stylex`'s `cwd` has no counterpart. `rootDir` and the absolute file name carry it.
- The compiler's warnings (`TransformOutput::warnings`) are dropped; comb has no channel for
  them on this path.
- The compile is not cached per module beyond what comb caches.
- `oj_stylex` stays linked: the stylesheet, resolution and the default compiler use it.
- In the oxc-only build, files the oxc front end hands to the SWC parser (raw brackets in JSX
  text, a few Flow `match` patterns) fail to compile. Flow itself compiles through Flow's
  parser.

This needs `transform_source_with_resolver` and the exported `ImportResolver` (commit
"take an import resolver without a host environment").

## Building

The patch depends on this package by a relative path that assumes the stylex checkout sits next
to the cometjs checkout; change it to your layout. comb's git dependencies must be reachable, or redirected with `[patch]`.

```sh
cargo build --release -p comb_cli                            # oj_stylex
cargo build --release -p comb_cli --features stylex-rust     # this compiler, both front ends
cargo build --release -p comb_cli --features stylex-rust-oxc # this compiler, oxc only
```

On Linux x86_64 (Rust 1.99.1, comb's release profile), stripped:

| Build | `comb` |
|---|---|
| `oj_stylex` only | 57.5 MB |
| `stylex-rust` (both front ends) | 77.8 MB (+35%) |
| `stylex-rust-oxc` (oxc only) | 72.7 MB (+26%) |

The oxc-only build saves 5.1 MB in comb. What it still adds is this compiler's core, the SWC
AST, visitors and utilities it uses as its IR, and ICU collation.

## Parity

`examples/stylex_parity.rs` (in the patch) compiles every listed module of an app through
the plugin's `Compiler::compile` with `oj_stylex` and with this compiler on each front end
(`swc`, `oxc`), and compares each pair: the code, the rules, the source maps and the sheet
`assemble` writes from each compiler's rules. It also reprints both outputs with
`oxc_codegen` (no comments, no redundant parentheses) to separate layout from content. With
`--time <passes>` it times each compiler single-threaded and breaks this compiler's time down
by `phase_timing` (parse and lowering, binding, core, emit). Built with `stylex-rust-oxc`,
it skips the `swc` compiler; `<out>/oxc-outputs.jsonl` holds the oxc front end's outputs, so
the two builds can be compared file for file.

```sh
cargo run --release -p comb_plugin_stylex --features stylex-rust --example stylex_parity -- \
  --root <app> --list <files> --options '<babel-plugin options>' \
  --layers '{"prefix":"stylex.atomic"}' --out <dir> --time 3
```

Results of this comparison on real app code are tracked outside this repository. In short:
the rules and the stylesheet matched for every module both compilers compiled; most code
differences are layout (this compiler keeps authored text, `oj_stylex` reprints the module);
this compiler wraps replaced arrows in parentheses; and the source-preserving emitter refuses
a few edits (comments between JSX attributes next to a rewritten `sx` prop). The two front
ends of this compiler gave byte-identical code, rules and source maps, and the oxc front end
gave byte-identical outputs in the default and the oxc-only build. Single-threaded compile
time is the same on both front ends and in both builds within measurement noise.
