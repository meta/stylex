//! Fast non-DoS-resistant hashing. Hash-map iteration order never reaches the output.

pub type HashMap<K, V> = stylex_css::utils::collections::FxHashMap<K, V>;
pub type HashSet<K> = stylex_css::utils::collections::FxHashSet<K>;
pub type IndexMap<K, V> = stylex_css::utils::collections::FxIndexMap<K, V>;
pub type IndexSet<K> = stylex_css::utils::collections::FxIndexSet<K>;
