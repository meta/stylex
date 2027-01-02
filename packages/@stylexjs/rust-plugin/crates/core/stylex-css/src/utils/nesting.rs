//! The depth past which the compiler stops descending into nested syntax.

/// Max CSS nesting depth. Deeper recursion can overflow the stack, which aborts the process.
pub const MAX_NESTING_DEPTH: usize = 64;
