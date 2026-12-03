# Notice

This project is MIT licensed; the terms are in [LICENSE](./LICENSE) and the
copyright there is the project's own. It contains third-party work, listed
below with its copyright holder and licence.

## StyleX

- **Upstream:** <https://github.com/facebook/stylex>
- **Copyright (c) Meta Platforms, Inc. and affiliates.**
- **Licence:** MIT

The compiler's observable behaviour (class-name hashing, property expansion,
value canonicalization, rule priorities) is StyleX's, and parts of the
implementation follow Meta's structure to match it exactly.

## styleq

- **Upstream:** <https://github.com/necolas/styleq>
- **Copyright (c) Nicolas Gallagher**
- **Licence:** MIT, text at
  [crates/stylex-styleq/LICENSE](./stylex-styleq/LICENSE)

[`crates/stylex-styleq`](./stylex-styleq) is a Rust port of the class-name
merger the StyleX runtime uses.

## postcss-value-parser

- **Upstream:** <https://github.com/TrySound/postcss-value-parser>
- **Copyright (c) Bogdan Chadkin**
- **Licence:** MIT, text at
  [crates/postcss-value-parser/LICENSE](./postcss-value-parser/LICENSE)

[`crates/postcss-value-parser`](./postcss-value-parser) carries this CSS
value scanner as its own dependency-free crate.

## fdlibm (as adapted by V8)

- **Upstream:** <http://www.netlib.org/fdlibm>, through V8's
  `src/base/ieee754.cc` (<https://github.com/v8/v8>)
- **Copyright (C) 1993 by Sun Microsystems, Inc.** Permission to use, copy,
  modify, and distribute this software is freely granted, provided that this
  notice is preserved.
- **Modifications Copyright 2016 the V8 project authors**, BSD-style licence

[`crates/stylex-js/src/fdlibm_pow.rs`](./stylex-js/src/fdlibm_pow.rs) is a Rust
port of that `pow` (V8 10.0.139 `src/base/ieee754.cc`, see
[PROVENANCE.md](./PROVENANCE.md)). Its `scalbn` follows musl (MIT). The fdlibm
notice, kept in the file:

> Copyright (C) 1993 by Sun Microsystems, Inc. All rights reserved.
>
> Developed at SunSoft, a Sun Microsystems, Inc. business.
> Permission to use, copy, modify, and distribute this
> software is freely granted, provided that this notice
> is preserved.

## oj_stylex

- **Upstream:** oj_stylex, part of oj (Lovable Labs)
- **Copyright (c) 2026 Lovable Labs**
- **Licence:** MIT

The pre-parse gate (`src/utils/transform/gate.rs`), a substring scan that
returns files that cannot reference StyleX without parsing them, follows
oj_stylex's `gate.rs`.

## SWC

- **Upstream:** <https://github.com/swc-project/swc>
- **Copyright (c) the SWC authors**
- **Licence:** Apache-2.0

The oxc front end's printer
([`crates/stylex-frontend-oxc/src/print_oxc`](./stylex-frontend-oxc/src/print_oxc))
reproduces `swc_ecma_codegen` 33.0.0's output byte for byte, so its layout rules
follow that crate's emitter (and 34.0's `()` after a `new` callee or member
object).

The oxc binder's TypeScript namespace pass
([`crates/stylex-frontend-oxc/src/bind/namespace.rs`](./stylex-frontend-oxc/src/bind/namespace.rs))
is a port of `swc_ecma_transforms_base` 51.0.1's `resolver/typescript.rs`, so
the oxc front end binds namespaces as SWC's resolver does.

## Flow

- **Upstream:** <https://github.com/facebook/flow>
- **Copyright (c) Meta Platforms, Inc. and affiliates.**
- **Licence:** MIT, text at
  [crates/flow-parser/LICENSE](./flow-parser/LICENSE)

[`crates/flow-parser`](./flow-parser) and
[`crates/flow-data-structure-wrapper`](./flow-data-structure-wrapper) are
Flow's Rust parser, vendored with small changes (see `PROVENANCE.md`). The oxc
front end parses Flow files with it.

## Everything else

Registry dependencies carry their own licence files; `Cargo.lock` records their
versions.
