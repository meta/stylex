use regex::Regex;
use std::sync::LazyLock as Lazy;

// A `var(--name)` reference anywhere in a style key. A key that holds one is
// named by what the brackets wrap, so a variable set in a `create` call is
// filed under the custom property it declares.
//
// The name class is narrower than the `IS_CSS_VAR` class below: a name holding
// a dash, an underscore or a capital is no reference to this expression. The
// expression is also unanchored, so it finds a reference inside a longer key.

// CSS dimension units including modern viewport and container units

// #region Relational selectors for .when() functions
pub static ANCESTOR_SELECTOR: Lazy<Regex> = Lazy::new(|| {
  Regex::new(r"^:where\(\.[0-9a-zA-Z_-]+(:[a-zA-Z-]+)\s+\*\)$")
    .expect("Ancestor selector regex is valid")
});

pub static DESCENDANT_SELECTOR: Lazy<Regex> = Lazy::new(|| {
  Regex::new(r"^:where\(:has\(\.[0-9a-zA-Z_-]+(:[a-zA-Z-]+)\)\)$")
    .expect("Descendant selector regex is valid")
});

pub static SIBLING_BEFORE_SELECTOR: Lazy<Regex> = Lazy::new(|| {
  Regex::new(r"^:where\(\.[0-9a-zA-Z_-]+(:[a-zA-Z-]+)\s+~\s+\*\)$")
    .expect("Sibling before selector regex is valid")
});

pub static SIBLING_AFTER_SELECTOR: Lazy<Regex> = Lazy::new(|| {
  Regex::new(r"^:where\(:has\(~\s\.[0-9a-zA-Z_-]+(:[a-zA-Z-]+)\)\)$")
    .expect("Sibling after selector regex is valid")
});

pub static ANY_SIBLING_SELECTOR: Lazy<Regex> = Lazy::new(|| {
  Regex::new(r"^:where\(\.[0-9a-zA-Z_-]+(:[a-zA-Z-]+)\s+~\s+\*,\s+:has\(~\s\.[0-9a-zA-Z_-]+(:[a-zA-Z-]+)\)\)$")
    .expect("Any sibling selector regex is valid")
});
// #endregion Relational selectors for .when() functions

// Matches pseudo-elements (::after) and pseudo-classes (:hover, :nth-child(2))
pub static PSEUDO_PART_REGEX: Lazy<Regex> = Lazy::new(|| {
  Regex::new(r"::[a-zA-Z-]+|:[a-zA-Z-]+(?:\([^)]*\))?").expect("Pseudo part regex is valid")
});

// Matches a word of a `background-position` value. It can touch a comma, `)` or
// `!important`. An escape such as `\,` and the test in `style(--x : end)` are
// not split.
pub static POSITION_WORD: Lazy<Regex> = Lazy::new(|| {
  Regex::new(
    r"(?:--(?:\\[0-9a-fA-F]{1,6} |\\.|[^ )\\])+ : [^)]*|\\[0-9a-fA-F]{1,6} |\\.|[^ ,)!\\])+",
  )
  .expect("Position word regex is valid")
});

// Matches .stylex or .consts file imports with optional extensions (.ts, .js,
// .tsx, .jsx)
