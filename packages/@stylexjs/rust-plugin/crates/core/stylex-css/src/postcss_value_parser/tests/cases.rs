// Cases from scripts/generate-value-parser-cases.mjs (stylex-swc-plugin). Every expectation is a
// literal answer from the JavaScript being stood in for; never edit one by eye.

/// One value, and what the JavaScript does with it.
pub(super) struct ParserCase {
  /// The declaration value, as an author would write it.
  pub input: &'static str,
  /// What serialising the parsed value back out produces. Equal to `input`
  /// for all but the `/*/` comment quirk documented on the module.
  pub output: &'static str,
  /// The node tree, one line per node, nested nodes indented by two.
  pub ast: &'static str,
}

/// The values from the generator's corpus that reach parser paths nothing else in the package
/// test covers.
pub(super) const PARSER_CASES: &[ParserCase] = &[
  ParserCase {
    input: "calc(100% /* half */ - 20px)",
    output: "calc(100% /* half */ - 20px)",
    ast: "function \"calc\" 0..28 before=\"\" after=\"\" nodes=7\n  word \"100%\" 5..9\n  space \" \" 9..10\n  comment \" half \" 10..20\n  space \" \" 20..21\n  word \"-\" 21..22\n  space \" \" 22..23\n  word \"20px\" 23..27",
  },
  ParserCase {
    input: "",
    output: "",
    ast: "",
  },
  ParserCase {
    input: "url(",
    output: "url(",
    ast: "function \"url\" 0..4 before=\"\" after=\"\" unclosed nodes=0",
  },
  ParserCase {
    input: "url(a\\)}b)",
    output: "url(a\\)}b)",
    ast: "function \"url\" 0..10 before=\"\" after=\"\" nodes=1\n  word \"a\\\\)}b\" 4..9",
  },
  ParserCase {
    input: "'SF Pro Text', 'SF Pro Icons', Helvetica Neue', 'Helvetica', sans-serif",
    output: "'SF Pro Text', 'SF Pro Icons', Helvetica Neue', 'Helvetica', sans-serif",
    ast: "string \"SF Pro Text\" 0..13 quote=\"'\"\ndiv \",\" 13..15 before=\"\" after=\" \"\nstring \"SF Pro Icons\" 15..29 quote=\"'\"\ndiv \",\" 29..31 before=\"\" after=\" \"\nword \"Helvetica\" 31..40\nspace \" \" 40..41\nword \"Neue\" 41..45\nstring \", \" 45..49 quote=\"'\"\nword \"Helvetica\" 49..58\nstring \", sans-serif\" 58..71 quote=\"'\" unclosed",
  },
  ParserCase {
    input: "url( a ",
    output: "url( a ",
    ast: "function \"url\" 0..7 before=\" \" after=\"\" unclosed nodes=2\n  word \"a\" 5..6\n  space \" \" 6..7",
  },
  ParserCase {
    input: "U+26",
    output: "U+26",
    ast: "unicode-range \"U+26\" 0..4",
  },
];

/// One serialisation that does not spell the tree out plainly — either
/// because an override replaced a node, or because a node was re-kinded
/// after parsing. Paired with the Rust that reproduces it by label.
pub(super) struct OverrideCase {
  /// Names the override the Rust side has to write to match.
  pub label: &'static str,
  /// The value parsed before the override runs.
  pub input: &'static str,
  /// What came out.
  pub output: &'static str,
}

/// 6 serialisations that an override or a re-kinded node changed.
pub(super) const OVERRIDE_CASES: &[OverrideCase] = &[
  OverrideCase {
    label: "function-to-bracket-list",
    input: " rgba(12,  54, 65 ) ",
    output: " rgba[12,54,65] ",
  },
  OverrideCase {
    label: "function-to-bracket-list-one-node",
    input: " rgba(12,  54, 65 ) ",
    output: "rgba[12,54,65]",
  },
  OverrideCase {
    label: "replace-nested-function",
    input: "calc(1px + var(--bar))",
    output: "calc(1px + 10px)",
  },
  OverrideCase {
    label: "override-declines-every-node",
    input: " rgba(12,  54, 65 ) ",
    output: " rgba(12,  54, 65 ) ",
  },
  OverrideCase {
    label: "function-retyped-as-word",
    input: " rgba(12,  54, 65 ) ",
    output: " rgba ",
  },
  OverrideCase {
    label: "function-retyped-as-unicode-range",
    input: " rgba(12,  54, 65 ) ",
    output: " 12,  54, 65 ",
  },
];
