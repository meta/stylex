# Third-party notices

The native addon (`native/*.node`) is built from the Rust crates below. The
full license and notice texts for every crate in its normal dependency graph
(`cargo tree -p stylex_rust_compiler --features node -e normal --target all`,
which also includes proc-macro and target-specific crates) are in
`RUST_DEPENDENCY_LICENSES.md`; `LICENSE_PROVENANCE.json` records where each
text came from.

- The StyleX compiler core in `crates/` is vendored from
  [stylex-swc-plugin](https://github.com/Dwlad90/stylex-swc-plugin) 0.19.2 under
  the MIT license: see `crates/LICENSE` (license text and copyright),
  `crates/NOTICE.md` (attribution) and `crates/PROVENANCE.md`
  (exact source and every local change).
- Flow's Rust parser in `crates/flow-parser` and
  `crates/flow-data-structure-wrapper` is vendored from
  [facebook/flow](https://github.com/facebook/flow) under the MIT license: see
  each crate's `LICENSE`, `crates/NOTICE.md` and `crates/PROVENANCE.md`.
- `crates/stylex-js/src/fdlibm_pow.rs` ports fdlibm's `pow` as V8 adapted it
  (Sun Microsystems' fdlibm notice, kept in the file; V8's changes under its
  BSD-style license): see `crates/NOTICE.md`.
- On Windows, macOS and 64-bit Linux (GNU) the addon uses mimalloc as its memory
  allocator through `swc_malloc`; `libmimalloc-sys` compiles Microsoft's mimalloc
  v2 C sources (MIT). On 32-bit ARM Linux (GNU), `swc_malloc` selects jemalloc
  through `tikv-jemallocator` (jemalloc's BSD-2-Clause license).

Every crate's license is its own. The table lists the crates of the
host-target graph (`cargo tree -e normal --features node`), except proc-macro
crates, with their declared licenses.

| Crate | Version | License | Source |
|---|---|---|---|
| aho-corasick | 1.1.5 | Unlicense OR MIT | crates.io |
| allocator-api2 | 0.2.21 | MIT OR Apache-2.0 | crates.io |
| anyhow | 1.0.104 | MIT OR Apache-2.0 | crates.io |
| arrayvec | 0.7.8 | MIT OR Apache-2.0 | crates.io |
| base64-simd | 0.8.0 | MIT | crates.io |
| bit-set | 0.8.0 | Apache-2.0 OR MIT | crates.io |
| bit-vec | 0.8.0 | Apache-2.0 OR MIT | crates.io |
| bitflags | 2.13.2 | MIT OR Apache-2.0 | crates.io |
| bytecount | 0.6.9 | Apache-2.0/MIT | crates.io |
| byteorder | 1.5.0 | Unlicense OR MIT | crates.io |
| castaway | 0.2.4 | MIT | crates.io |
| cfg-if | 1.0.5 | MIT OR Apache-2.0 | crates.io |
| colored | 3.1.1 | MPL-2.0 | crates.io |
| compact_str | 0.10.0 | MIT | crates.io |
| concurrent_lru | 0.2.0 | MIT | crates.io |
| convert_case | 0.10.0 | MIT | crates.io |
| convert_case | 0.12.0 | MIT | crates.io |
| cow-utils | 0.1.3 | MIT | crates.io |
| crc32fast | 1.5.0 | MIT OR Apache-2.0 | crates.io |
| crossbeam-utils | 0.8.21 | MIT OR Apache-2.0 | crates.io |
| cssparser | 0.38.0 | MPL-2.0 | crates.io |
| ctor | 1.0.13 | Apache-2.0 OR MIT | crates.io |
| darling | 0.20.11 | MIT | crates.io |
| darling_core | 0.20.11 | MIT | crates.io |
| dashmap | 6.2.1 | MIT | crates.io |
| derive_builder | 0.20.2 | MIT OR Apache-2.0 | crates.io |
| derive_builder_core | 0.20.2 | MIT OR Apache-2.0 | crates.io |
| derive_more | 2.1.1 | MIT | crates.io |
| dragonbox_ecma | 0.1.12 | Apache-2.0 WITH LLVM-exception OR BSL-1.0 | crates.io |
| dtoa | 1.0.10 | MIT OR Apache-2.0 | crates.io |
| dtoa-short | 0.3.5 | MPL-2.0 | crates.io |
| dupe | 0.9.1 | MIT OR Apache-2.0 | crates.io |
| either | 1.19.0 | MIT OR Apache-2.0 | crates.io |
| endian-type | 0.2.0 | MIT | crates.io |
| env_logger | 0.10.2 | MIT OR Apache-2.0 | crates.io |
| equivalent | 1.0.3 | Apache-2.0 OR MIT | crates.io |
| escape-simd | 0.1.1 | MIT AND Apache-2.0 | crates.io |
| fancy-regex | 0.19.2 | MIT | crates.io |
| fast-glob | 1.0.0 | MIT | crates.io |
| fastrand | 2.3.0 | Apache-2.0 OR MIT | crates.io |
| flate2 | 1.1.5 | MIT OR Apache-2.0 | crates.io |
| float-cmp | 0.10.0 | MIT | crates.io |
| flow_data_structure_wrapper | 0.0.0 | MIT | vendored (crates/, facebook/flow) |
| flow_parser | 0.0.0 | MIT | vendored (crates/, facebook/flow) |
| fnv | 1.0.7 | Apache-2.0 / MIT | crates.io |
| foldhash | 0.2.0 | Zlib | crates.io |
| futures | 0.3.34 | MIT OR Apache-2.0 | crates.io |
| futures-channel | 0.3.34 | MIT OR Apache-2.0 | crates.io |
| futures-core | 0.3.34 | MIT OR Apache-2.0 | crates.io |
| futures-executor | 0.3.34 | MIT OR Apache-2.0 | crates.io |
| futures-io | 0.3.34 | MIT OR Apache-2.0 | crates.io |
| futures-sink | 0.3.34 | MIT OR Apache-2.0 | crates.io |
| futures-task | 0.3.34 | MIT OR Apache-2.0 | crates.io |
| futures-util | 0.3.34 | MIT OR Apache-2.0 | crates.io |
| halfbrown | 0.4.0 | Apache-2.0/MIT | crates.io |
| hashbrown | 0.14.5 | MIT OR Apache-2.0 | crates.io |
| hashbrown | 0.16.1 | MIT OR Apache-2.0 | crates.io |
| hashbrown | 0.17.1 | MIT OR Apache-2.0 | crates.io |
| humantime | 2.1.0 | MIT/Apache-2.0 | crates.io |
| icu_collator | 2.3.1 | Unicode-3.0 | crates.io |
| icu_collator_data | 2.3.0 | Unicode-3.0 | crates.io |
| icu_collections | 2.3.0 | Unicode-3.0 | crates.io |
| icu_locale_core | 2.4.0 | Unicode-3.0 | crates.io |
| icu_locale_fallback | 2.3.0 | Unicode-3.0 | crates.io |
| icu_locale_fallback_data | 2.3.0 | Unicode-3.0 | crates.io |
| icu_normalizer | 2.3.0 | Unicode-3.0 | crates.io |
| icu_normalizer_data | 2.3.0 | Unicode-3.0 | crates.io |
| icu_properties | 2.3.0 | Unicode-3.0 | crates.io |
| icu_provider | 2.4.0 | Unicode-3.0 | crates.io |
| ident_case | 1.0.1 | MIT/Apache-2.0 | crates.io |
| indexmap | 2.14.2 | Apache-2.0 OR MIT | crates.io |
| is-terminal | 0.4.15 | MIT | crates.io |
| itertools | 0.15.0 | MIT OR Apache-2.0 | crates.io |
| itoa | 1.0.18 | MIT OR Apache-2.0 | crates.io |
| json-escape-simd | 3.1.3 | MIT | crates.io |
| json-strip-comments | 3.1.0 | MIT | crates.io |
| libc | 0.2.191 | MIT OR Apache-2.0 | crates.io |
| libloading | 0.9.0 | ISC | crates.io |
| libmimalloc-sys | 0.1.49 | MIT | crates.io |
| libz-rs-sys | 0.5.4 | Zlib | crates.io |
| link-section | 0.19.3 | Apache-2.0 OR MIT | crates.io |
| linux-raw-sys | 0.12.1 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | crates.io |
| litemap | 0.8.3 | Unicode-3.0 | crates.io |
| lock_api | 0.4.14 | MIT OR Apache-2.0 | crates.io |
| log | 0.4.34 | MIT OR Apache-2.0 | crates.io |
| logos | 0.16.1 | MIT OR Apache-2.0 | crates.io |
| logos-codegen | 0.16.1 | MIT OR Apache-2.0 | crates.io |
| memchr | 2.8.3 | Unlicense OR MIT | crates.io |
| mimalloc | 0.1.52 | MIT | crates.io |
| murmur2 | 0.1.0 | Apache-2.0 | crates.io |
| napi | 3.16.1 | MIT | crates.io |
| napi-derive-backend | 7.0.0 | MIT | crates.io |
| napi-sys | 3.4.1 | MIT | crates.io |
| nibble_vec | 0.1.0 | MIT | crates.io |
| nodejs-built-in-modules | 1.0.0 | MIT | crates.io |
| nohash-hasher | 0.2.0 | Apache-2.0 OR MIT | crates.io |
| nonmax | 0.5.5 | MIT OR Apache-2.0 | crates.io |
| num-bigint | 0.5.1 | MIT OR Apache-2.0 | crates.io |
| num-integer | 0.1.47 | MIT OR Apache-2.0 | crates.io |
| num-traits | 0.2.19 | MIT OR Apache-2.0 | crates.io |
| once_cell | 1.21.4 | MIT OR Apache-2.0 | crates.io |
| outref | 0.5.2 | MIT | crates.io |
| oxc_allocator | 0.158.0 | MIT | crates.io |
| oxc_ast | 0.158.0 | MIT | crates.io |
| oxc_ast_visit | 0.158.0 | MIT | crates.io |
| oxc_codegen | 0.158.0 | MIT | crates.io |
| oxc_data_structures | 0.158.0 | MIT | crates.io |
| oxc_diagnostics | 0.158.0 | MIT | crates.io |
| oxc_ecmascript | 0.158.0 | MIT | crates.io |
| oxc_estree | 0.158.0 | MIT | crates.io |
| oxc_index | 5.0.1 | MIT | crates.io |
| oxc_parser | 0.158.0 | MIT | crates.io |
| oxc_regular_expression | 0.158.0 | MIT | crates.io |
| oxc_resolver | 11.24.3 | MIT | crates.io |
| oxc_semantic | 0.158.0 | MIT | crates.io |
| oxc_sourcemap | 9.0.0 | BSD-3-Clause | crates.io |
| oxc_span | 0.158.0 | MIT | crates.io |
| oxc_str | 0.158.0 | MIT | crates.io |
| oxc_syntax | 0.158.0 | MIT | crates.io |
| package-json | 0.5.0 | MIT | crates.io |
| parking_lot_core | 0.9.12 | MIT OR Apache-2.0 | crates.io |
| path-clean | 1.0.1 | MIT OR Apache-2.0 | crates.io |
| pathdiff | 0.2.3 | MIT/Apache-2.0 | crates.io |
| percent-encoding | 2.3.2 | MIT OR Apache-2.0 | crates.io |
| phf | 0.14.0 | MIT | crates.io |
| phf_generator | 0.14.0 | MIT | crates.io |
| phf_shared | 0.14.0 | MIT | crates.io |
| pin-project-lite | 0.2.17 | Apache-2.0 OR MIT | crates.io |
| pnp | 0.12.12 | BSD-2-Clause | crates.io |
| postcss_value_parser | 0.19.2 | MIT | vendored (crates/) |
| potential_utf | 0.1.6 | Unicode-3.0 | crates.io |
| pretty_env_logger | 0.5.0 | MIT/Apache-2.0 | crates.io |
| proc-macro2 | 1.0.107 | MIT OR Apache-2.0 | crates.io |
| psm | 0.1.32 | MIT OR Apache-2.0 | crates.io |
| quote | 1.0.47 | MIT OR Apache-2.0 | crates.io |
| radix_fmt | 1.0.0 | Apache-2.0 | crates.io |
| radix_trie | 0.3.0 | MIT | crates.io |
| ref-cast | 1.0.25 | MIT OR Apache-2.0 | crates.io |
| regex | 1.13.1 | MIT OR Apache-2.0 | crates.io |
| regex-automata | 0.4.18 | MIT OR Apache-2.0 | crates.io |
| regex-syntax | 0.8.11 | MIT OR Apache-2.0 | crates.io |
| regress | 0.12.0 | MIT OR Apache-2.0 | crates.io |
| rustc-hash | 2.1.3 | Apache-2.0 OR MIT | crates.io |
| rustix | 1.1.4 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | crates.io |
| ryu | 1.0.23 | Apache-2.0 OR BSL-1.0 | crates.io |
| ryu-js | 1.0.3 | Apache-2.0 OR BSL-1.0 | crates.io |
| scopeguard | 1.2.0 | MIT OR Apache-2.0 | crates.io |
| self_cell | 1.3.0 | Apache-2.0 OR GPL-2.0-only | crates.io |
| semver | 1.0.28 | MIT OR Apache-2.0 | crates.io |
| serde | 1.0.229 | MIT OR Apache-2.0 | crates.io |
| serde_core | 1.0.229 | MIT OR Apache-2.0 | crates.io |
| serde_json | 1.0.154 | MIT OR Apache-2.0 | crates.io |
| simd-json | 0.18.1 | Apache-2.0 OR MIT | crates.io |
| simdutf8 | 0.1.5 | MIT OR Apache-2.0 | crates.io |
| siphasher | 1.0.4 | MIT OR Apache-2.0 | crates.io |
| slab | 0.4.12 | MIT | crates.io |
| smallvec | 1.16.4 | MIT OR Apache-2.0 | crates.io |
| smawk | 0.3.3 | MIT | crates.io |
| smol_str | 0.3.7 | MIT OR Apache-2.0 | crates.io |
| stable_deref_trait | 1.2.1 | MIT OR Apache-2.0 | crates.io |
| stacker | 0.1.25 | MIT OR Apache-2.0 | crates.io |
| static_assertions | 1.1.0 | MIT OR Apache-2.0 | crates.io |
| strsim | 0.11.1 | MIT | crates.io |
| stylex_ast | 0.19.2 | MIT | vendored (crates/) |
| stylex_atoms | 0.19.2 | MIT | vendored (crates/) |
| stylex_constants | 0.19.2 | MIT | vendored (crates/) |
| stylex_css | 0.19.2 | MIT | vendored (crates/) |
| stylex_css_parser | 0.19.2 | MIT | vendored (crates/) |
| stylex_diagnostics | 0.19.2 | MIT | vendored (crates/) |
| stylex_enums | 0.19.2 | MIT | vendored (crates/) |
| stylex_evaluator | 0.19.2 | MIT | vendored (crates/) |
| stylex_frontend_oxc | 0.19.2 | MIT | this repository (crates/) |
| stylex_js | 0.19.2 | MIT | vendored (crates/) |
| stylex_macros | 0.19.2 | MIT | vendored (crates/) |
| stylex_nested_config | 0.19.2 | MIT | vendored (crates/) |
| stylex_oxc_ast | 0.19.2 | MIT | this repository (crates/) |
| stylex_path_resolver | 0.19.2 | MIT | vendored (crates/) |
| stylex_regex | 0.19.2 | MIT | vendored (crates/) |
| stylex_stack | 0.19.2 | MIT | this repository (crates/) |
| stylex_state | 0.19.2 | MIT | vendored (crates/) |
| stylex_state_index | 0.19.2 | MIT | vendored (crates/) |
| stylex_structures | 0.19.2 | MIT | vendored (crates/) |
| stylex_styleq | 0.19.2 | MIT | vendored (crates/) |
| stylex_transform | 0.19.2 | MIT | vendored (crates/) |
| stylex_types | 0.19.2 | MIT | vendored (crates/) |
| stylex_utils | 0.19.2 | MIT | vendored (crates/) |
| stylex_values | 0.19.2 | MIT | this repository (crates/) |
| swc_malloc | 1.2.5 | Apache-2.0 | crates.io |
| syn | 2.0.119 | MIT OR Apache-2.0 | crates.io |
| syn | 3.0.9 | MIT OR Apache-2.0 | crates.io |
| synstructure | 0.14.0 | MIT | crates.io |
| termcolor | 1.4.1 | Unlicense OR MIT | crates.io |
| textwrap | 0.16.2 | MIT | crates.io |
| thiserror | 2.0.21 | MIT OR Apache-2.0 | crates.io |
| tinystr | 0.8.5 | Unicode-3.0 | crates.io |
| tracing | 0.1.44 | MIT | crates.io |
| tracing-core | 0.1.36 | MIT | crates.io |
| unicode-id-start | 1.5.0 | (MIT OR Apache-2.0) AND Unicode-3.0 | crates.io |
| unicode-ident | 1.0.27 | (MIT OR Apache-2.0) AND Unicode-3.0 | crates.io |
| unicode-linebreak | 0.1.5 | Apache-2.0 | crates.io |
| unicode-segmentation | 1.13.3 | MIT OR Apache-2.0 | crates.io |
| unicode-width | 0.2.3 | MIT OR Apache-2.0 | crates.io |
| unicode-xid | 0.2.6 | MIT OR Apache-2.0 | crates.io |
| utf16_iter | 1.1.0 | Apache-2.0 OR MIT | crates.io |
| utf8_iter | 1.1.0 | Apache-2.0 OR MIT | crates.io |
| utf_types | 1.0.0 | Apache-2.0 OR MIT | crates.io |
| value-trait | 0.12.1 | Apache-2.0/MIT | crates.io |
| vsimd | 0.8.0 | MIT | crates.io |
| write16 | 1.0.0 | Apache-2.0 OR MIT | crates.io |
| writeable | 0.6.4 | Unicode-3.0 | crates.io |
| xxhash-rust | 0.8.18 | BSL-1.0 | crates.io |
| yoke | 0.8.4 | Unicode-3.0 | crates.io |
| zerofrom | 0.1.8 | Unicode-3.0 | crates.io |
| zerotrie | 0.2.5 | Unicode-3.0 | crates.io |
| zerovec | 0.11.9 | Unicode-3.0 | crates.io |
| zlib-rs | 0.5.4 | Zlib | crates.io |
| zmij | 1.0.23 | MIT | crates.io |
| zmij_ecma | 1.0.23 | MIT | crates.io |
