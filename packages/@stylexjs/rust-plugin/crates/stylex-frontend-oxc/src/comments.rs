//! Comment placement with the SWC lexer's rules.
//!
//! SWC decides while lexing whether a comment trails the token before it or
//! leads the token after it:
//!
//! - a block comment trails when no line break separates it from the previous
//!   token and that token "can have a trailing comment" (a semicolon, `{`,
//!   `}`, a literal other than a JSX attribute string, an identifier or a
//!   contextual keyword, JSX text), or when
//!   it is followed directly by `;`;
//! - a line comment trails unless a line break comes first or the previous
//!   token is a binary operator.
//!
//! Trailing comments are keyed by the end of the previous token, leading ones
//! by the start of the next token. Comments after the last token trail it;
//! in a file without tokens they lead at the file start.

use oxc_ast::{Comment, CommentKind};
use oxc_parser::{Kind, Token};
use rustc_hash::FxHashSet;
use swc_core::common::{
  BytePos, Span,
  comments::{self, Comments, SingleThreadedComments},
};
use swc_core::ecma::atoms::AtomStoreCell;

/// The words SWC's lexer reads as reserved-word tokens (`Await` through
/// `Yield`; it never produces its `Module` token). Comments after them never
/// trail, also when the word is a property name, a private name (`#if`), or
/// spelled with escapes.
const SWC_KEYWORDS: &[&str] = &[
  "await",
  "break",
  "case",
  "catch",
  "class",
  "const",
  "continue",
  "debugger",
  "default",
  "delete",
  "do",
  "else",
  "export",
  "extends",
  "false",
  "finally",
  "for",
  "function",
  "if",
  "import",
  "in",
  "instanceof",
  "let",
  "new",
  "null",
  "return",
  "super",
  "switch",
  "this",
  "throw",
  "true",
  "try",
  "typeof",
  "var",
  "void",
  "while",
  "with",
  "yield",
];

const BINARY_OPERATORS: &[&str] = &[
  "==", "!=", "===", "!==", "<=", ">=", "<<", ">>", ">>>", "**", "||", "&&", "??", "+", "-", "*",
  "/", "%", "<", ">", "|", "^", "&",
];

/// What SWC's lexer knows about the token before a comment.
#[derive(Clone, Copy)]
struct Prev {
  end: u32,
  can_have_trailing: bool,
  is_bin_op: bool,
}

pub(crate) struct Input<'a> {
  pub source: &'a str,
  /// `file.start_pos.0` minus the offset of the source in the parsed text.
  pub base: u32,
  pub comments: &'a [Comment],
  pub tokens: &'a [Token],
  /// End offsets of JSX attribute strings.
  pub jsx_string_ends: &'a FxHashSet<u32>,
  /// End of the shebang line, if any.
  pub shebang_end: Option<u32>,
  /// The offset where the input starts (0 for a module).
  pub start: u32,
}

fn classify(source: &str, token: &Token, jsx_string_ends: &FxHashSet<u32>) -> Prev {
  let text = &source[token.start() as usize..token.end() as usize];
  let kind = token.kind();
  let can_have_trailing = match kind {
    Kind::Str => !jsx_string_ends.contains(&token.end()),
    Kind::JSXText | Kind::RegExp => true,
    // SWC lexes `#` and then the name as a word.
    Kind::PrivateIdentifier => !is_swc_keyword(&text[1..]),
    Kind::NoSubstitutionTemplate
    | Kind::TemplateHead
    | Kind::TemplateMiddle
    | Kind::TemplateTail => false,
    _ if kind.is_number() => true,
    _ if kind == Kind::Ident || kind.is_any_keyword() => !is_swc_keyword(text),
    _ => matches!(text, ";" | "{" | "}"),
  };
  let is_bin_op = !matches!(kind, Kind::Str | Kind::JSXText | Kind::RegExp)
    && !kind.is_number()
    && BINARY_OPERATORS.contains(&text);
  Prev {
    end: token.end(),
    can_have_trailing,
    is_bin_op,
  }
}

/// Whether SWC's lexer reads the word `text` (as written, escapes included)
/// as a reserved-word token. A word that starts with a letter goes through
/// its keyword table after `\u` escapes are decoded; one that starts with an
/// escape is always an identifier.
fn is_swc_keyword(text: &str) -> bool {
  if !text.contains('\\') {
    return SWC_KEYWORDS.contains(&text);
  }
  if text.starts_with('\\') {
    return false;
  }
  let mut word = String::with_capacity(text.len());
  let mut rest = text;
  while let Some(index) = rest.find("\\u") {
    word.push_str(&rest[..index]);
    rest = &rest[index + 2..];
    let (digits, len) = match rest.strip_prefix('{') {
      Some(braced) => match braced.find('}') {
        Some(end) => (&braced[..end], end + 2),
        None => return false,
      },
      None => (rest.get(..4).unwrap_or(""), 4),
    };
    match u32::from_str_radix(digits, 16)
      .ok()
      .and_then(char::from_u32)
    {
      Some(c) => word.push(c),
      None => return false,
    }
    rest = &rest[len.min(rest.len())..];
  }
  word.push_str(rest);
  SWC_KEYWORDS.contains(&word.as_str())
}

fn has_line_break(text: &str) -> bool {
  text
    .chars()
    .any(|c| matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}'))
}

/// Where a comment goes: before the token at `at` (leading) or after the
/// token ending at `at` (trailing). Offsets are into `Input::source`.
pub(crate) struct Placement<'c> {
  pub comment: &'c Comment,
  pub leading: bool,
  pub at: u32,
  pub line: bool,
  /// The text between the delimiters.
  pub text: std::ops::Range<usize>,
}

/// Places every comment of `input` with SWC's lexer rules, in order.
pub(crate) fn place<'c>(input: &Input<'c>, mut sink: impl FnMut(Placement<'c>)) {
  for comment in input.comments {
    let start = comment.span.start;
    let end = comment.span.end;
    // The token before the comment, or the shebang, or nothing.
    let index = input.tokens.partition_point(|t| t.end() <= start);
    let prev = match index.checked_sub(1).map(|i| &input.tokens[i]) {
      Some(token) => Some(classify(input.source, token, input.jsx_string_ends)),
      None => input.shebang_end.filter(|e| *e <= start).map(|e| Prev {
        end: e,
        can_have_trailing: false,
        is_bin_op: false,
      }),
    };
    let prev_hi = prev.map_or(input.start, |p| p.end);
    let had_line_break = has_line_break(&input.source[prev_hi as usize..start as usize]);
    let can_have_trailing = prev.is_some_and(|p| p.can_have_trailing);
    let is_bin_op = prev.is_some_and(|p| p.is_bin_op);
    let line = matches!(comment.kind, CommentKind::Line);
    let text = if line {
      start as usize + 2..end as usize
    } else {
      start as usize + 2..(end as usize).saturating_sub(2).max(start as usize + 2)
    };
    // Before the first token every comment leads.
    let is_for_next = prev.is_none()
      || if line {
        had_line_break || is_bin_op
      } else {
        let next_is_semi = input.source.as_bytes().get(end as usize) == Some(&b';');
        (had_line_break || !can_have_trailing) && !(!had_line_break && next_is_semi)
      };
    let (leading, at) = if !is_for_next {
      (false, prev_hi)
    } else {
      match input
        .tokens
        .get(input.tokens.partition_point(|t| t.start() < end))
      {
        Some(next) => (true, next.start()),
        None if prev.is_none() => (true, input.start),
        None => (false, prev_hi),
      }
    };
    sink(Placement {
      comment,
      leading,
      at,
      line,
      text,
    });
  }
}

pub(crate) fn attach(input: &Input<'_>, out: &SingleThreadedComments) {
  let pos = |offset: u32| BytePos(input.base + offset);
  // A local store, as SWC's lexer uses: comment text does not stay in the
  // thread's global atom store.
  let atoms = AtomStoreCell::default();
  place(input, |placement| {
    let swc_comment = comments::Comment {
      kind: if placement.line {
        comments::CommentKind::Line
      } else {
        comments::CommentKind::Block
      },
      span: Span::new(
        pos(placement.comment.span.start),
        pos(placement.comment.span.end),
      ),
      text: atoms.atom(&input.source[placement.text.clone()]),
    };
    if placement.leading {
      out.add_leading(pos(placement.at), swc_comment);
    } else {
      out.add_trailing(pos(placement.at), swc_comment);
    }
  });
}
