//! Comments attached to oxc nodes with SWC's rules (see `comments` for the
//! lexer rules): a comment leads the token after it or trails the token
//! before it, and is keyed by that token's start (leading) or end
//! (trailing). A node's leading comments are those at its span's start,
//! its trailing comments those at its span's end, as SWC's
//! `Comments::get_leading(span.lo)` and `get_trailing(span.hi)` read them.

use oxc_ast::ast::{Comment, JSXAttributeValue, Program};
use oxc_ast_visit::Visit;
use oxc_parser::Token;
use oxc_span::Span;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::comments::{Input, place};
use crate::{Dialect, SourceType};

/// A comment and where it was attached.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AttachedComment {
  /// `//` (true) or `/* */` (false).
  pub line: bool,
  /// The whole comment, delimiters included.
  pub span: Span,
  /// The text between the delimiters, as offsets.
  pub text_start: u32,
  pub text_end: u32,
}

impl AttachedComment {
  /// The text between the delimiters.
  pub fn text<'s>(&self, source: &'s str) -> &'s str {
    &source[self.text_start as usize..self.text_end as usize]
  }
}

/// Leading and trailing comments by token position.
#[derive(Clone, Debug, Default)]
pub struct CommentMap {
  leading: FxHashMap<u32, Vec<AttachedComment>>,
  trailing: FxHashMap<u32, Vec<AttachedComment>>,
}

/// End offsets of JSX attribute string values (SWC's lexer gives those
/// strings no trailing comments).
fn jsx_string_ends(program: &Program<'_>) -> FxHashSet<u32> {
  struct Ends(FxHashSet<u32>);
  impl<'a> Visit<'a> for Ends {
    fn visit_jsx_attribute_value(&mut self, it: &JSXAttributeValue<'a>) {
      if let JSXAttributeValue::StringLiteral(s) = it {
        self.0.insert(s.span.end);
      }
      oxc_ast_visit::walk::walk_jsx_attribute_value(self, it);
    }
  }
  let mut ends = Ends(FxHashSet::default());
  ends.visit_program(program);
  ends.0
}

impl CommentMap {
  /// Attaches `program`'s comments (`program` parsed from `source` with
  /// tokens).
  pub fn new(source: &str, program: &Program<'_>, tokens: &[Token]) -> Self {
    Self::from_parts(
      source,
      &program.comments,
      tokens,
      &jsx_string_ends(program),
      program.hashbang.as_ref().map(|h| h.span.end),
    )
  }

  fn from_parts(
    source: &str,
    comments: &[Comment],
    tokens: &[Token],
    jsx_string_ends: &FxHashSet<u32>,
    shebang_end: Option<u32>,
  ) -> Self {
    let mut map = Self::default();
    place(
      &Input {
        source,
        base: 0,
        comments,
        tokens,
        jsx_string_ends,
        shebang_end,
        start: 0,
      },
      |placement| {
        let comment = AttachedComment {
          line: placement.line,
          span: placement.comment.span,
          text_start: placement.text.start as u32,
          text_end: placement.text.end as u32,
        };
        let side = if placement.leading {
          &mut map.leading
        } else {
          &mut map.trailing
        };
        side.entry(placement.at).or_default().push(comment);
      },
    );
    map
  }

  /// Parses `source` (with tokens) and attaches its comments.
  pub fn parse(source: &str, dialect: Dialect, source_type: SourceType) -> Result<Self, String> {
    let allocator = oxc_allocator::Allocator::default();
    let ret = oxc_parser::Parser::new(
      &allocator,
      source,
      crate::oxc_source_type(dialect, source_type),
    )
    .with_options(crate::parse_options(false))
    .with_config(oxc_parser::config::TokensParserConfig)
    .parse();
    if let Some(error) = ret.diagnostics.first() {
      return Err(error.message.to_string());
    }
    Ok(Self::new(source, &ret.program, &ret.tokens))
  }

  /// Comments leading the token that starts at `pos`.
  pub fn leading(&self, pos: u32) -> &[AttachedComment] {
    self.leading.get(&pos).map_or(&[], Vec::as_slice)
  }

  /// Comments trailing the token that ends at `pos`.
  pub fn trailing(&self, pos: u32) -> &[AttachedComment] {
    self.trailing.get(&pos).map_or(&[], Vec::as_slice)
  }

  /// A node's leading comments (at its span's start).
  pub fn leading_of(&self, span: Span) -> &[AttachedComment] {
    self.leading(span.start)
  }

  /// A node's trailing comments (at its span's end).
  pub fn trailing_of(&self, span: Span) -> &[AttachedComment] {
    self.trailing(span.end)
  }

  /// Every position with leading comments, and the comments.
  pub fn all_leading(&self) -> impl Iterator<Item = (u32, &[AttachedComment])> {
    self.leading.iter().map(|(at, c)| (*at, c.as_slice()))
  }

  /// Every position with trailing comments, and the comments.
  pub fn all_trailing(&self) -> impl Iterator<Item = (u32, &[AttachedComment])> {
    self.trailing.iter().map(|(at, c)| (*at, c.as_slice()))
  }
}
