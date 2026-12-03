/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Stack guard (added when vendoring into StyleX, see PROVENANCE.md). The
//! parser recurses without a bound, so deeply nested input (`????...T`,
//! `renders renders ...`) could overflow the stack and abort the process.
//! Every node goes through `with_loc`, which calls [`check`]: when less than
//! [`RED_ZONE`] bytes of stack are left, parsing unwinds with a
//! [`DepthExceeded`] payload, which callers catch with
//! `std::panic::catch_unwind`. `resume_unwind` skips the panic hook, so
//! nothing is printed.

/// Stack left below which parsing stops.
pub const RED_ZONE: usize = 1 << 20;

/// The unwind payload when parsing ran out of stack.
#[derive(Debug, Clone, Copy)]
pub struct DepthExceeded;

/// Stack left below which dropping an AST node moves to a fresh stack.
const DROP_RED_ZONE: usize = 256 << 10;
/// The stack each such move maps.
const DROP_STACK: usize = 8 << 20;

/// Unwinds with [`DepthExceeded`] if less than [`RED_ZONE`] bytes of stack
/// are left.
#[inline]
pub fn check() {
    if stylex_stack::remaining_stack().is_some_and(|left| left < RED_ZONE) {
        std::panic::resume_unwind(Box::new(DepthExceeded));
    }
}

/// Called by the `Drop` of [`Expression`], [`Statement`] and [`Type`]. The
/// parser builds operator chains in a loop, so the parse's own stack checks
/// do not bound how deep the tree is, and the drop recurses once per level.
/// When less than [`DROP_RED_ZONE`] bytes of stack are left and this is the
/// node's last strong reference, this handle is swapped for one to
/// `placeholder` (a leaf) and dropped on a fresh stack. Only the handle moves,
/// so a reference another thread takes or drops meanwhile changes nothing but
/// which stack frees the node.
///
/// [`Expression`]: crate::ast::expression::Expression
/// [`Statement`]: crate::ast::statement::Statement
/// [`Type`]: crate::ast::types::Type
#[inline]
pub(crate) fn drop_node<N>(slot: &mut std::sync::Arc<N>, placeholder: impl FnOnce(&N) -> N) {
    if stylex_stack::remaining_stack().is_some_and(|left| left < DROP_RED_ZONE)
        && std::sync::Arc::strong_count(slot) == 1
    {
        let leaf = std::sync::Arc::new(placeholder(slot));
        let node = std::mem::replace(slot, leaf);
        stylex_stack::maybe_grow(DROP_RED_ZONE, DROP_STACK, move || drop(node));
    }
}

/// Called by the `Drop` of the qualified type names (`a.b.c`), JSX member
/// names (`<a.b.c>`) and `match` member patterns, which the parser also
/// builds in loops: when less than [`DROP_RED_ZONE`] bytes of
/// stack are left, `slot` is swapped for `placeholder` and dropped on a
/// fresh stack.
#[inline]
pub(crate) fn drop_field<V>(slot: &mut V, placeholder: impl FnOnce() -> V) {
    if stylex_stack::remaining_stack().is_some_and(|left| left < DROP_RED_ZONE) {
        let value = std::mem::replace(slot, placeholder());
        stylex_stack::maybe_grow(DROP_RED_ZONE, DROP_STACK, move || drop(value));
    }
}

#[cfg(test)]
mod tests {
    use super::DepthExceeded;
    use crate::parse_program_without_file;

    const LEVELS: usize = 100_000;

    /// Runs `work` on a thread with `stack` bytes of stack.
    fn on_thread<R: Send + 'static>(stack: usize, work: impl FnOnce() -> R + Send + 'static) -> R {
        std::thread::Builder::new()
            .stack_size(stack)
            .spawn(work)
            .unwrap()
            .join()
            .unwrap()
    }

    /// The parser builds operator chains, qualified type names, JSX member
    /// names and `match` member patterns in loops,
    /// so their depth is not bounded by the stack the parse ran on. Dropping
    /// them recurses once per level and must not overflow a small stack.
    #[test]
    fn deep_chains_drop_on_a_small_stack() {
        for source in [
            format!("{}a;", "a&&".repeat(LEVELS)),
            format!("{}a;", "a+".repeat(LEVELS)),
            format!("{}a;", "a??".repeat(LEVELS)),
            format!("type T = a{};", ".b".repeat(10 * LEVELS)),
            format!("type T = typeof a{};", ".b".repeat(10 * LEVELS)),
            format!("<A{} />;", ".B".repeat(10 * LEVELS)),
            format!("const v = match (x) {{ a{} => 1 }};", ".b".repeat(10 * LEVELS)),
        ] {
            let program = on_thread(2 << 20, move || {
                let options = crate::ParseOptions {
                    pattern_matching: true,
                    ..Default::default()
                };
                let (program, errors) =
                    parse_program_without_file(false, None, Some(options), Ok(&source));
                assert!(errors.is_empty(), "{errors:?}");
                program
            });
            on_thread(64 << 10, move || drop(program));
        }
    }

    /// Some recursion in the parser does not pass through `with_loc`: member,
    /// call and indexed type chains, parenthesized types, `typeof` arguments
    /// and `match` patterns, blocks, `!` after an expression, and helpers that
    /// follow chains built in loops (a JSX element's names, the removal of a
    /// trailing comment along an operator chain). Each stops with
    /// [`DepthExceeded`] before the stack runs out. The parser stops them with
    /// [`DepthExceeded`] before the stack runs out.
    #[test]
    fn deep_member_and_call_chains_stop_with_depth_exceeded() {
        for source in [
            format!("type T = number{};", "[]".repeat(LEVELS)),
            format!("a{};", ".b".repeat(LEVELS)),
            format!("f{};", "()".repeat(LEVELS)),
            format!("a{};", "?.b".repeat(LEVELS)),
            format!("a{};", "[0]".repeat(LEVELS)),
            format!("<A{0}></A{0}>;", ".B".repeat(10 * LEVELS)),
            format!("<A{}></B>;", ".B".repeat(10 * LEVELS)),
            format!(
                "const v = match (x) {{ {}a{} => 1 }};",
                "(".repeat(LEVELS),
                ")".repeat(LEVELS)
            ),
            format!("type T = {}a{};", "(".repeat(LEVELS), ")".repeat(LEVELS)),
            format!("type T = typeof {}a{};", "(".repeat(LEVELS), ")".repeat(LEVELS)),
            format!("{}{}", "{".repeat(LEVELS), "}".repeat(LEVELS)),
            format!("a{};", "!".repeat(LEVELS)),
            // With comments attached, the trailing comment of a statement that
            // ends before a line break is removed along the expression's right
            // edge.
            format!("x = {}a /* c */\ny;", "a ** ".repeat(LEVELS)),
        ] {
            let payload = on_thread(2 << 20, move || {
                std::panic::catch_unwind(|| {
                    let options = crate::ParseOptions {
                        pattern_matching: true,
                        ..Default::default()
                    };
                    drop(parse_program_without_file(false, None, Some(options), Ok(&source)));
                })
                .unwrap_err()
            });
            assert!(payload.is::<DepthExceeded>());
        }
    }
}
