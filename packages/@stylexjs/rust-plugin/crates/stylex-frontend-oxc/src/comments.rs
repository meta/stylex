//! Comment placement with the SWC lexer's rules: a comment is a trailing
//! comment of the token before it when no line break separates them, else a
//! leading comment of the token after it. Keys are `BytePos` of that token's
//! end (trailing) or start (leading).

use oxc_ast::ast::Program;
use swc_core::common::{SourceFile, comments::SingleThreadedComments};

pub(crate) fn attach(file: &SourceFile, program: &Program<'_>, comments: &SingleThreadedComments) {
  let _ = (file, program, comments);
  // OWNER: lowering child (js). Implement with differential tests against the
  // SWC lexer (see tests/differential.rs).
}

pub(crate) fn attach_source(file: &SourceFile, source: &str, comments: &SingleThreadedComments) {
  let _ = (file, source, comments);
}
