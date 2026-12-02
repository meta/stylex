//! The values the StyleX style transformers read.
//!
//! The evaluator folds each StyleX call's argument to a value. Everything below
//! that point (flattening, validation, pre-rules, CSS generation, rule ordering)
//! reads the folded value as plain data in these types, never an AST node, so
//! it does not depend on the parser or evaluator that produced it.
//!
//! The model keeps exactly what the transformers observe of a folded value:
//!
//! - Object properties stay in the order the evaluator produced them, repeats
//!   included, with the key spelled as written (identifier, string, number,
//!   computed). Readers decide how a repeat or a key kind behaves, as the
//!   reference compiler's readers each do.
//! - Literal kinds stay distinct (a number is not a string; a string that is
//!   not valid Unicode is kept apart, as some readers refuse it).
//! - A value that is not plain data (an identifier, a template with
//!   substitutions, a binary or call expression...) is [`Value::Opaque`]: a
//!   kind and an [`Origin`] the front end resolves through [`ValueHost`]. No
//!   AST node is ever held inside a value.
//! - Every node has an [`Origin`], an opaque handle the front end maps back to
//!   the source it was folded from, so an error about a value is framed where
//!   the reference compiler frames it.

use std::{fmt, num::NonZeroU64};

/// Where a value came from, as a handle only the front end that built the
/// value can read: the conversion (`source`) and the node's index in it.
/// [`Origin::NONE`] marks a value the compiler made itself.
///
/// A front end gives each conversion a source it never reuses, so it can tell
/// its own nodes from any other conversion's.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Origin(Option<(NonZeroU64, u32)>);

impl Origin {
  pub const NONE: Origin = Origin(None);

  /// The handle for node `index` of conversion `source`.
  pub fn new(source: NonZeroU64, index: u32) -> Self {
    Origin(Some((source, index)))
  }

  /// The conversion the node came from, or `None` for a value the compiler made.
  pub fn source(self) -> Option<NonZeroU64> {
    self.0.map(|(source, _)| source)
  }

  /// The node's index in its conversion, or `None` for a value the compiler made.
  pub fn index(self) -> Option<u32> {
    self.0.map(|(_, index)| index)
  }

  pub fn is_none(self) -> bool {
    self.0.is_none()
  }
}

impl fmt::Debug for Origin {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self.0 {
      Some((source, index)) => write!(f, "Origin({source}:{index})"),
      None => f.write_str("Origin(none)"),
    }
  }
}

/// A value and where it came from.
#[derive(Clone, Debug, PartialEq)]
pub struct Node {
  pub value: Value,
  pub origin: Origin,
}

impl Node {
  pub fn new(value: Value, origin: Origin) -> Self {
    Self { value, origin }
  }

  /// A value the compiler made, with no source.
  pub fn made(value: Value) -> Self {
    Self {
      value,
      origin: Origin::NONE,
    }
  }

  pub fn string(value: impl Into<String>) -> Self {
    Self::made(Value::String(value.into()))
  }

  pub fn number(value: f64) -> Self {
    Self::made(Value::Number(value))
  }

  /// The node read through parentheses, as most readers look at a value.
  pub fn unparenthesized(&self) -> &Node {
    let mut node = self;
    while let Value::Opaque(Opaque {
      kind: OpaqueKind::Paren(inner),
    }) = &node.value
    {
      node = inner;
    }
    node
  }
}

/// A folded value.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
  Null,
  /// `undefined` as a value. The SWC front end keeps an `undefined`
  /// identifier as [`OpaqueKind::Ident`], as its readers resolve the name.
  Undefined,
  Bool(bool),
  Number(f64),
  String(String),
  /// A string with a lone surrogate, as UTF-16 code units.
  IllFormedString(Box<[u16]>),
  /// A big integer literal, in decimal.
  BigInt(String),
  Regex {
    pattern: String,
    flags: String,
  },
  JsxText(String),
  Array(Vec<Option<Element>>),
  Object(Object),
  Opaque(Opaque),
}

impl Value {
  pub fn as_str(&self) -> Option<&str> {
    match self {
      Value::String(value) => Some(value),
      _ => None,
    }
  }

  pub fn as_object(&self) -> Option<&Object> {
    match self {
      Value::Object(object) => Some(object),
      _ => None,
    }
  }

  pub fn as_array(&self) -> Option<&[Option<Element>]> {
    match self {
      Value::Array(items) => Some(items),
      _ => None,
    }
  }

  pub fn is_object(&self) -> bool {
    matches!(self, Value::Object(_))
  }

  /// Whether this is a literal (string, number, boolean, `null`, big integer,
  /// regular expression or JSX text).
  pub fn is_literal(&self) -> bool {
    matches!(
      self,
      Value::Null
        | Value::Bool(_)
        | Value::Number(_)
        | Value::String(_)
        | Value::IllFormedString(_)
        | Value::BigInt(_)
        | Value::Regex { .. }
        | Value::JsxText(_)
    )
  }

  /// The identifier name, for an opaque identifier.
  pub fn as_ident(&self) -> Option<&str> {
    match self {
      Value::Opaque(Opaque {
        kind: OpaqueKind::Ident(name),
      }) => Some(name),
      _ => None,
    }
  }

  /// The ESTree kind of the expression this value was folded from, as
  /// diagnostics name it.
  pub fn node_kind(&self) -> &'static str {
    match self {
      Value::Null => "NullLiteral",
      Value::Undefined => "Identifier",
      Value::Bool(_) => "BooleanLiteral",
      Value::Number(_) => "NumericLiteral",
      Value::String(_) | Value::IllFormedString(_) => "StringLiteral",
      Value::BigInt(_) => "BigIntLiteral",
      Value::Regex { .. } => "RegExpLiteral",
      Value::JsxText(_) => "JSXText",
      Value::Array(_) => "ArrayExpression",
      Value::Object(_) => "ObjectExpression",
      Value::Opaque(opaque) => opaque.node_kind(),
    }
  }
}

/// An array element: a value, or a spread of one.
#[derive(Clone, Debug, PartialEq)]
pub struct Element {
  pub spread: bool,
  pub node: Node,
}

/// An object, as its properties in order.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Object {
  pub props: Vec<Prop>,
}

impl Object {
  pub fn new(props: Vec<Prop>) -> Self {
    Self { props }
  }

  /// An object of plain `key: value` properties with string keys.
  pub fn from_pairs(pairs: impl IntoIterator<Item = (String, Node)>) -> Self {
    Self {
      props: pairs
        .into_iter()
        .map(|(key, value)| Prop::KeyValue(KeyValue::new(Key::Str(key), value)))
        .collect(),
    }
  }

  /// The `key: value` properties, skipping spreads and methods.
  pub fn key_values(&self) -> impl Iterator<Item = &KeyValue> {
    self.props.iter().filter_map(Prop::as_key_value)
  }
}

/// One property of an object.
#[derive(Clone, Debug, PartialEq)]
pub enum Prop {
  /// `key: value`, or a shorthand `{ key }` (an identifier value).
  KeyValue(KeyValue),
  /// `...value`. The folded objects the transformers read have none; readers
  /// refuse one as the reference does.
  Spread,
  /// A method, getter, setter or assignment property.
  Other,
}

impl Prop {
  pub fn as_key_value(&self) -> Option<&KeyValue> {
    match self {
      Prop::KeyValue(key_value) => Some(key_value),
      _ => None,
    }
  }
}

/// A `key: value` property.
#[derive(Clone, Debug, PartialEq)]
pub struct KeyValue {
  pub key: Key,
  pub value: Node,
  /// Written as `{ key }`.
  pub shorthand: bool,
}

impl KeyValue {
  pub fn new(key: Key, value: Node) -> Self {
    Self {
      key,
      value,
      shorthand: false,
    }
  }
}

/// A property key, as written.
#[derive(Clone, Debug, PartialEq)]
pub enum Key {
  Ident(String),
  Str(String),
  /// A string key with a lone surrogate, as UTF-16 code units.
  IllFormedStr(Box<[u16]>),
  Num(f64),
  /// In decimal.
  BigInt(String),
  Computed(ComputedKey),
}

/// The expression of a computed key, as far as a key reader looks at it.
#[derive(Clone, Debug, PartialEq)]
pub enum ComputedKey {
  /// A literal; holds a literal [`Value`].
  Literal(Value),
  Template(Template),
  /// A parenthesized key expression. Some key readers look through it, some refuse it.
  Paren(Box<ComputedKey>),
  /// Any other expression, by ESTree kind.
  Other(&'static str),
}

/// A template literal, as far as the transformers read one without the front end.
#[derive(Clone, Debug, PartialEq)]
pub struct Template {
  /// The text of a template with no substitutions and one quasi; `None` for
  /// any other template.
  pub simple: Option<TemplateText>,
}

/// The cooked text of a template without substitutions.
#[derive(Clone, Debug, PartialEq)]
pub enum TemplateText {
  Text(String),
  /// The cooked text has a lone surrogate.
  IllFormed,
  /// An invalid escape left no cooked text.
  Missing,
}

/// A value that is not plain data: the front end resolves it on request.
#[derive(Clone, Debug, PartialEq)]
pub struct Opaque {
  pub kind: OpaqueKind,
}

#[derive(Clone, Debug, PartialEq)]
pub enum OpaqueKind {
  /// An identifier, by name. The front end resolves its binding.
  Ident(String),
  /// A template literal. The front end folds one with substitutions.
  Template(Template),
  /// A binary expression; `logical` for `||`, `&&` and `??`. The front end
  /// folds it to a number on request.
  Binary { logical: bool },
  /// A call expression.
  Call,
  /// A parenthesized value.
  Paren(Box<Node>),
  /// Any other expression, by ESTree kind (an arrow function, a member expression...).
  Other(&'static str),
}

impl Opaque {
  pub fn new(kind: OpaqueKind) -> Self {
    Self { kind }
  }

  pub fn node_kind(&self) -> &'static str {
    match &self.kind {
      OpaqueKind::Ident(_) => "Identifier",
      OpaqueKind::Template(_) => "TemplateLiteral",
      OpaqueKind::Binary { logical: true } => "LogicalExpression",
      OpaqueKind::Binary { logical: false } => "BinaryExpression",
      OpaqueKind::Call => "CallExpression",
      OpaqueKind::Paren(_) => "ParenthesizedExpression",
      OpaqueKind::Other(kind) => kind,
    }
  }
}

/// What the transformers ask of the front end that folded their values.
///
/// A front end answers for the nodes it built, found by their [`Origin`]. A
/// node the compiler made ([`Origin::NONE`]) is answered from its value alone,
/// as the reference compiler answers for a node it made itself.
pub trait ValueHost {
  /// Raises `message` as an error about `node`, framed where it came from.
  fn fail_at(&mut self, node: &Node, message: &str) -> !;

  /// The value an identifier's binding is initialised with, or `None` for a
  /// name with no binding the front end can read.
  fn resolve_ident(&mut self, node: &Node) -> Option<Node>;

  /// The string a template literal with substitutions folds to.
  fn template_text(&mut self, node: &Node) -> String;

  /// The number a binary expression folds to.
  fn binary_number(&mut self, node: &Node) -> f64;
}

#[cfg(test)]
mod tests;
