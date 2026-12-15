//! Workspace-wide collection types; use these instead of `rustc-hash` or `indexmap` directly.
//!
//! Use the `Fx` maps, or the `FxIndex` ones with a `// JS-parity:` comment when order shows.

pub use indexmap::{IndexMap, IndexSet};
pub use rustc_hash::{FxBuildHasher, FxHashMap, FxHashSet, FxHasher};

/// Insertion-ordered `IndexMap` with `Fx` hashing.
pub type FxIndexMap<K, V> = IndexMap<K, V, FxBuildHasher>;

/// `IndexSet` with `Fx` hashing.
pub type FxIndexSet<T> = IndexSet<T, FxBuildHasher>;
