//! Binding identity for the IR (stage A2): assigns `SyntaxContext`s with the
//! semantics of SWC's `resolver(unresolved_mark, top_level_mark, typescript)`
//! from `oxc_semantic` scopes. Stage A1 runs SWC's resolver on the IR instead.
