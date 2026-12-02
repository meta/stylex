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

/// Unwinds with [`DepthExceeded`] if less than [`RED_ZONE`] bytes of stack
/// are left.
#[inline]
pub fn check() {
    if stylex_stack::remaining_stack().is_some_and(|left| left < RED_ZONE) {
        std::panic::resume_unwind(Box::new(DepthExceeded));
    }
}
