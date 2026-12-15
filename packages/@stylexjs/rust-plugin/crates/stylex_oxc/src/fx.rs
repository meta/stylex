//! Fast hashing for every map and set in the front end (the core's `stylex_css::utils::collections`
//! types under short names). Keys are short strings and small integers from one file, so a
//! DoS-resistant hasher (std's SipHash) buys nothing here. Hash-map iteration order never reaches
//! the output.

pub type HashMap<K, V> = stylex_css::utils::collections::FxHashMap<K, V>;
pub type HashSet<K> = stylex_css::utils::collections::FxHashSet<K>;
pub type IndexMap<K, V> = stylex_css::utils::collections::FxIndexMap<K, V>;
pub type IndexSet<K> = stylex_css::utils::collections::FxIndexSet<K>;
