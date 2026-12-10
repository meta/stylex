# corpus2008

The StyleX inputs from #2008's tests (meta/stylex `feat/stylex-rust-port` 86aa3b91,
`packages/@stylexjs/rust-plugin`), compared with the Babel plugin at this checkout.

- `corpus.json` holds each program with its filename, plugin options and syntax. It comes from
  string literals in #2008's Rust tests, goldens, Flow tests and JS suites, and from capturing every
  transform and every Babel call while its own `cargo test` and Node suites ran. Inputs past 16 KiB
  and the resource-limit tests are left out.
- `run.cjs` compiles each case with the Babel plugin and with `js/babel.js`, and compares
  Babel-printed code, ordered metadata, CSS under three `processStylexRules` configs, warnings and
  errors (`tools/fuzz2/differ.cjs`). It is the gate step `corpus2008 vs Babel`, with ids
  `corpus2008 > <origin> > <hash>`.
- `known.json` maps each filed difference to its item in `FAILURES.md`. Those cases get no id. A
  fixed one shows up in `staleKnown` and gains its id. Remove it from the file.
- `extract.cjs` rebuilds the corpus from a #2008 checkout and capture logs. Ids are content
  hashes, so unchanged cases keep their ids.

Not compared (counted only): inputs Babel cannot parse, crashes inside the Babel plugin, early
errors only hermes-parser skips, and captured `env` callbacks that close over test state.
