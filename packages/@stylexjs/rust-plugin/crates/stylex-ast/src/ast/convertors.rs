use std::borrow::Cow;

use anyhow::anyhow;
use stylex_macros::{stylex_panic, stylex_unimplemented};
use stylex_oxc_ast::{
  AstBuilder, Atom, DUMMY_SP, alloc_keep,
  allocator::Vec as ArenaVec,
  ast::{
    CallExpression, Expression, IdentifierReference, NumberBase, ObjectExpression, ObjectProperty,
    ObjectPropertyKind, StringLiteral, TemplateElement, TemplateElementValue, TemplateLiteral,
    UnaryOperator, VariableDeclarator,
  },
  clone_keep,
  str::{JSStr, Str},
};
use stylex_utils::{node_kind::get_expr_node_kind, number::to_js_string, string::utf16_length};

use stylex_constants::constants::messages::{
  ILLEGAL_PROP_VALUE, INVALID_UTF8, SPREAD_NOT_SUPPORTED,
};

use super::{
  factories::{
    create_big_int_lit, create_boolean_lit, create_ident, create_null_lit, create_number_lit,
    create_string_lit,
  },
  views::{MemberProp, Prop, PropName, prop_name, prop_of},
};

/// Reads a member property's static key: ident name, string value, or JS `String(Number)`.
/// `None` for private names, non-literal computed keys and invalid UTF-8.
pub fn convert_member_prop_to_string(prop: MemberProp<'_, '_>) -> Option<String> {
  match prop {
    MemberProp::Ident(ident) => Some(ident.name.to_string()),
    MemberProp::Computed(expr) => convert_static_member_key_expr_to_string(normalize_expr(expr)),
    MemberProp::PrivateName(_) => None,
  }
}

/// Unwraps parentheses (iteratively, spans preserved); see [`normalize_expr_mut`].
pub fn normalize_expr<'b, 'a>(mut expr: &'b Expression<'a>) -> &'b Expression<'a> {
  while let Expression::ParenthesizedExpression(paren) = expr {
    expr = &paren.expression;
  }
  expr
}

/// The call a declarator is initialized by, read through parentheses; `None` otherwise.
pub fn init_call<'b, 'a>(
  var_declarator: &'b VariableDeclarator<'a>,
) -> Option<&'b CallExpression<'a>> {
  match var_declarator.init.as_ref().map(normalize_expr) {
    Some(Expression::CallExpression(call)) => Some(call),
    _ => None,
  }
}

/// Mutable counterpart to [`normalize_expr`]; spans are preserved.
pub fn normalize_expr_mut<'b, 'a>(mut expr: &'b mut Expression<'a>) -> &'b mut Expression<'a> {
  while let Expression::ParenthesizedExpression(paren) = expr {
    expr = &mut paren.expression;
  }
  expr
}

fn convert_static_member_key_expr_to_string(expr: &Expression<'_>) -> Option<String> {
  match expr {
    Expression::StringLiteral(s) => s.value.as_str().map(|value| value.to_string()),
    Expression::NumericLiteral(n) => Some(to_js_string(n.value)),
    Expression::BigIntLiteral(big_int) => Some(big_int_digits(big_int.value.as_str())),
    Expression::TemplateLiteral(tpl) => tpl_cooked_str(tpl).map(str::to_string),
    _ => None,
  }
}

/// A bigint literal's value as JavaScript prints it: base-10 digits with any sign.
/// oxc already stores the base-10 digits without underscores.
#[inline]
pub fn big_int_digits(value: &str) -> String {
  value.to_string()
}

/// SWC's `convert_lit_to_number`, for any expression: booleans, numbers and numeric strings
/// convert; anything else is refused with its node kind.
pub fn convert_lit_to_number(lit_num: &Expression<'_>) -> Result<f64, anyhow::Error> {
  match lit_num {
    Expression::BooleanLiteral(value) => Ok(if value.value { 1.0 } else { 0.0 }),
    Expression::NumericLiteral(num) => Ok(num.value),
    Expression::StringLiteral(strng) => {
      let string_value = convert_atom_to_string(&strng.value);
      match string_value.parse::<f64>() {
        Ok(num) => Ok(num),
        Err(_) => Err(anyhow!("Value is not a number: {}", string_value)),
      }
    },
    _ => Err(anyhow!(
      "Value is not a number: {}",
      get_expr_node_kind(lit_num)
    )),
  }
}

/// The cooked text of a template with one quasi and no interpolation, borrowed.
/// Panics like [`convert_tpl_to_string_lit`] when the quasi has no UTF-8 cooked text.
pub fn tpl_cooked_str<'a>(tpl: &TemplateLiteral<'a>) -> Option<&'a str> {
  if !tpl.expressions.is_empty() || tpl.quasis.len() != 1 {
    return None;
  }

  let quasi = &tpl.quasis[0];
  let value = match quasi.value.cooked.as_ref() {
    Some(cooked) => match cooked.as_str() {
      Some(value) => value,
      None => stylex_panic!("Failed to extract a string value from the expression."),
    },
    None => stylex_panic!("Failed to extract cooked value from template literal element."),
  };

  Some(value)
}

/// A template with one quasi and no interpolation, as a string literal.
pub fn convert_tpl_to_string_lit<'a>(
  b: &AstBuilder<'a>,
  tpl: &TemplateLiteral<'a>,
) -> Option<Expression<'a>> {
  tpl_cooked_str(tpl).map(|value| Expression::StringLiteral(b_box(b, create_string_lit(b, value))))
}

fn b_box<'a, T>(b: &AstBuilder<'a>, value: T) -> stylex_oxc_ast::allocator::Box<'a, T> {
  stylex_oxc_ast::allocator::Box::new_in(value, b)
}

pub fn convert_simple_tpl_to_str_expr<'a>(
  b: &AstBuilder<'a>,
  expr: Expression<'a>,
) -> Expression<'a> {
  match &expr {
    Expression::TemplateLiteral(tpl) => convert_tpl_to_string_lit(b, tpl).unwrap_or(expr),
    _ => expr,
  }
}

pub fn convert_concat_to_tpl_expr<'a>(b: &AstBuilder<'a>, expr: Expression<'a>) -> Expression<'a> {
  match &expr {
    Expression::CallExpression(call_expr) => {
      concat_call_to_template_literal(b, call_expr).unwrap_or(expr)
    },
    _ => expr,
  }
}

pub(crate) fn concat_call_to_template_literal<'a>(
  b: &AstBuilder<'a>,
  call_expr: &CallExpression<'a>,
) -> Option<Expression<'a>> {
  use stylex_oxc_ast::allocator::GetAllocator;

  let Expression::StaticMemberExpression(member_expr) = &call_expr.callee else {
    return None;
  };

  if member_expr.property.name.as_str() != "concat" {
    return None;
  }

  let base_string = extract_str_lit_ref(&member_expr.object)?;
  let allocator = b.allocator();

  let mut exprs = ArenaVec::new_in(b);
  let mut quasis = ArenaVec::new_in(b);

  quasis.push(template_element(b, base_string, false));

  for (i, arg) in call_expr.arguments.iter().enumerate() {
    let Some(expr) = arg.as_expression() else {
      continue;
    };

    exprs.push(clone_keep(expr, allocator));

    let is_last = i == call_expr.arguments.len() - 1;
    quasis.push(template_element(b, "", is_last));
  }

  Some(Expression::new_template_literal(DUMMY_SP, quasis, exprs, b))
}

/// A template element whose raw and cooked text are both `text`.
pub fn template_element<'a>(b: &AstBuilder<'a>, text: &str, tail: bool) -> TemplateElement<'a> {
  TemplateElement::new(
    DUMMY_SP,
    TemplateElementValue {
      raw: Str::from_str_in(text, b),
      cooked: Some(JSStr::from_str_in(text, b)),
    },
    tail,
    b,
  )
}

pub fn create_number_expr<'a>(b: &AstBuilder<'a>, value: f64) -> Expression<'a> {
  Expression::NumericLiteral(b_box(b, create_number_lit(b, value)))
}

/// A number spelled the way Babel's generator spells it: `0` for `-0`, and `NaN` and `Infinity`
/// as the globals, unlike [`create_number_expr`], which leaves the emitter to invent `0 / 0`.
/// Each is built in the shape its text parses back to: a negative number is `-` applied to its
/// magnitude, and `NaN`/`Infinity` are identifiers.
pub fn create_js_number_expr<'a>(b: &AstBuilder<'a>, value: f64) -> Expression<'a> {
  if value.is_nan() {
    return create_ident_expr(b, "NaN");
  }
  if value < 0.0 {
    return Expression::new_unary_expression(
      DUMMY_SP,
      UnaryOperator::UnaryNegation,
      create_js_number_expr(b, -value),
      b,
    );
  }
  if value.is_infinite() {
    return create_ident_expr(b, "Infinity");
  }
  // `-0` is not below zero; it prints and parses back as `0`.
  let value = if value == 0.0 { 0.0 } else { value };
  Expression::new_numeric_literal(
    DUMMY_SP,
    value,
    Some(Str::from_str_in(&to_js_string(value), b)),
    NumberBase::Decimal,
    b,
  )
}

/// A bigint literal from its base-10 digits.
pub fn create_big_int_expr<'a>(b: &AstBuilder<'a>, value: &str) -> Expression<'a> {
  Expression::BigIntLiteral(b_box(b, create_big_int_lit(b, value)))
}

pub fn create_string_expr<'a>(b: &AstBuilder<'a>, value: &str) -> Expression<'a> {
  Expression::StringLiteral(b_box(b, create_string_lit(b, value)))
}

pub fn create_bool_expr<'a>(b: &AstBuilder<'a>, value: bool) -> Expression<'a> {
  Expression::BooleanLiteral(b_box(b, create_boolean_lit(b, value)))
}

/// Whether an identifier is the language's `undefined` (shadowing is refused upstream).
pub fn is_js_undefined(ident: &IdentifierReference<'_>) -> bool {
  ident.name.as_str() == "undefined"
}

pub fn create_ident_expr<'a>(b: &AstBuilder<'a>, value: &str) -> Expression<'a> {
  Expression::Identifier(b_box(b, create_ident(b, value)))
}

pub fn create_null_expr<'a>(b: &AstBuilder<'a>) -> Expression<'a> {
  Expression::NullLiteral(b_box(b, create_null_lit(b)))
}

/// SWC's `Ident::is_valid_ascii_start`: `$`, `_` and ASCII letters.
fn is_valid_ascii_start(byte: u8) -> bool {
  byte == b'$' || byte == b'_' || byte.is_ascii_alphabetic()
}

/// SWC's `Ident::is_valid_ascii_continue`: `$`, `_`, ASCII letters and digits.
fn is_valid_ascii_continue(byte: u8) -> bool {
  byte == b'$' || byte == b'_' || byte.is_ascii_alphanumeric()
}

fn is_valid_start(c: char) -> bool {
  match c.is_ascii() {
    true => is_valid_ascii_start(c as u8),
    false => unicode_id_start::is_id_start_unicode(c),
  }
}

fn is_valid_continue(c: char) -> bool {
  match c.is_ascii() {
    true => is_valid_ascii_continue(c as u8),
    false => unicode_id_start::is_id_continue_unicode(c),
  }
}

/// SWC's `Ident::verify_symbol(key).is_ok()`: not reserved (in sloppy code, in a module's
/// strict code, or as a strict binding) and a valid identifier.
fn verifies_as_symbol(key: &str) -> bool {
  let reserved = matches!(
    key,
    "break"
      | "case"
      | "catch"
      | "class"
      | "const"
      | "continue"
      | "debugger"
      | "default"
      | "delete"
      | "do"
      | "else"
      | "enum"
      | "export"
      | "extends"
      | "false"
      | "finally"
      | "for"
      | "function"
      | "if"
      | "import"
      | "in"
      | "instanceof"
      | "new"
      | "null"
      | "package"
      | "return"
      | "super"
      | "switch"
      | "this"
      | "throw"
      | "true"
      | "try"
      | "typeof"
      | "var"
      | "void"
      | "while"
      | "with"
      // Reserved in strict mode, with `await` for a module.
      | "await"
      | "implements"
      | "interface"
      | "let"
      | "private"
      | "protected"
      | "public"
      | "static"
      | "yield"
      // Reserved as a strict binding.
      | "eval"
      | "arguments"
  );

  if reserved {
    return false;
  }

  let mut chars = key.chars();
  match chars.next() {
    Some(first) => is_valid_start(first) && chars.all(is_valid_continue),
    None => false,
  }
}

fn should_wrap_prop_name_key_with_quotes(key: &str) -> bool {
  // Reserved words are lowercase ASCII, so any other ASCII character skips the lookups.
  if let Some((&first, rest)) = key.as_bytes().split_first()
    && first.is_ascii()
    && is_valid_ascii_start(first)
    && rest
      .iter()
      .all(|byte| byte.is_ascii() && is_valid_ascii_continue(*byte))
    && key.bytes().any(|byte| !byte.is_ascii_lowercase())
  {
    return false;
  }

  if verifies_as_symbol(key) {
    return false;
  }

  !is_reserved_word(key)
}

/// The words SWC's parser reserves outside strict mode and modules (its
/// `Context::default().is_reserved_word` with the `verify` feature on).
fn is_reserved_word(word: &str) -> bool {
  matches!(
    word,
    "null"
      | "true"
      | "false"
      | "break"
      | "case"
      | "catch"
      | "continue"
      | "debugger"
      | "default"
      | "do"
      | "export"
      | "else"
      | "finally"
      | "for"
      | "function"
      | "if"
      | "return"
      | "switch"
      | "throw"
      | "try"
      | "var"
      | "const"
      | "while"
      | "with"
      | "new"
      | "this"
      | "super"
      | "class"
      | "extends"
      | "import"
      | "in"
      | "instanceof"
      | "typeof"
      | "void"
      | "delete"
      | "enum"
  )
}

/// Whether a key is written as a string literal (`'--x'`) rather than an identifier (`color`)
/// when the compiler writes an object property for it.
pub fn key_needs_quotes(value: &str) -> bool {
  should_wrap_prop_name_key_with_quotes(value)
}

/// The key and `computed` flag of a property named `value`: an identifier when it may be
/// written as one, else a string literal.
pub fn convert_string_to_prop_name<'a>(
  b: &AstBuilder<'a>,
  value: &str,
) -> stylex_oxc_ast::ast::PropertyKey<'a> {
  use stylex_oxc_ast::{ast::PropertyKey, str::Ident};

  if should_wrap_prop_name_key_with_quotes(value) {
    PropertyKey::StringLiteral(b_box(b, create_string_lit(b, value)))
  } else {
    PropertyKey::new_static_identifier(DUMMY_SP, Ident::from_str_in(value, b), b)
  }
}

/// The key-value pair a property stands for. oxc keeps a shorthand's key and value on the
/// node already, so reading through this is reading the property itself.
pub fn expanded_shorthand_prop<'b, 'a>(prop: &'b ObjectProperty<'a>) -> &'b ObjectProperty<'a> {
  prop
}

/// Rewrites a shorthand name in place into its key-value pair (`{ a }` to `{ a: a }`).
pub fn expand_shorthand_prop(prop: &mut ObjectProperty<'_>) {
  if prop_of(prop).as_shorthand().is_some() {
    prop.shorthand = false;
  }
}

/// A string literal's length in UTF-16 code units; handles unpaired surrogates without panicking.
pub fn atom_utf16_length(atom: &JSStr<'_>) -> usize {
  match atom.as_str() {
    Some(value) => utf16_length(value),
    None => atom.len_utf16(),
  }
}

/// The character at a UTF-16 index of `atom`; `None` past the end.
/// Half of an astral character answers U+FFFD, matching the engine fold and `charAt` (a decided
/// exemption from `guidelines/stack/RUST.md`).
pub fn atom_utf16_char_at(atom: &JSStr<'_>, index: usize) -> Option<char> {
  let unit = atom.encode_utf16().nth(index)?;

  Some(char::from_u32(u32::from(unit)).unwrap_or(char::REPLACEMENT_CHARACTER))
}

pub fn convert_atom_to_string(atom: &JSStr<'_>) -> String {
  match atom.as_str() {
    Some(value) => value.to_string(),
    None => stylex_panic!("{}", INVALID_UTF8),
  }
}

pub fn convert_wtf8_to_atom(atom: &JSStr<'_>) -> Atom {
  match atom.as_str() {
    Some(value) => Atom::from(value),
    None => stylex_panic!("{}", INVALID_UTF8),
  }
}

pub fn convert_str_lit_to_string(str_lit: &StringLiteral<'_>) -> String {
  convert_str_lit_to_str_ref(str_lit).to_string()
}

/// A string literal's text, borrowed; refuses lone surrogates like the owned form.
/// Kept apart from [`extract_str_lit_ref`] because each has a different user-facing message.
pub fn convert_str_lit_to_str_ref<'a>(str_lit: &StringLiteral<'a>) -> &'a str {
  match str_lit.value.as_str() {
    Some(value) => value,
    None => stylex_panic!("{}", INVALID_UTF8),
  }
}

pub fn convert_str_lit_to_atom(str_lit: &StringLiteral<'_>) -> Atom {
  match str_lit.value.as_str() {
    Some(value) => Atom::from(value),
    None => stylex_panic!("{}", INVALID_UTF8),
  }
}

pub fn extract_tpl_cooked_value<'a>(elem: &TemplateElement<'a>) -> &'a str {
  match elem.value.cooked.as_ref() {
    Some(cooked) => match cooked.as_str() {
      Some(value) => value,
      None => stylex_panic!("{}", INVALID_UTF8),
    },
    None => stylex_panic!(
      "Template literal element has no cooked value (contains an invalid escape sequence)."
    ),
  }
}

pub fn convert_atom_to_str_ref<'a>(atom: &JSStr<'a>) -> &'a str {
  match atom.as_str() {
    Some(value) => value,
    None => stylex_panic!("Failed to convert SWC Atom to string (invalid WTF-8 encoding)."),
  }
}

/// A literal's value as a string: strings, numbers (as JavaScript prints them) and bigints;
/// `None` for any other expression.
pub fn convert_lit_to_string(value: &Expression<'_>) -> Option<String> {
  match value {
    Expression::StringLiteral(strng) => Some(convert_str_lit_to_string(strng)),
    Expression::NumericLiteral(num) => Some(to_js_string(num.value)),
    Expression::BigIntLiteral(big_int) => Some(big_int_digits(big_int.value.as_str())),
    _ => None,
  }
}

/// A string literal's text; `None` for any other expression.
pub fn extract_str_lit_ref<'a>(lit: &Expression<'a>) -> Option<&'a str> {
  match lit {
    Expression::StringLiteral(strng) => Some(convert_atom_to_str_ref(&strng.value)),
    _ => None,
  }
}

/// A key's authored name, borrowed for identifiers and strings; numbers, big integers and
/// computed keys are spelled out. [`convert_key_value_to_str`] is the owned form.
pub fn key_value_name<'a>(key_value: &ObjectProperty<'a>) -> Cow<'a, str> {
  match prop_name(key_value) {
    PropName::Ident(ident) => Cow::Borrowed(ident.name.as_str()),
    PropName::Str(strng) => Cow::Borrowed(convert_str_lit_to_str_ref(strng)),
    PropName::Num(num) => Cow::Owned(to_js_string(num.value)),
    PropName::BigInt(big_int) => Cow::Owned(big_int_digits(big_int.value.as_str())),
    PropName::Computed(expr) => Cow::Owned(match expr {
      Expression::TemplateLiteral(tpl) => match tpl_cooked_str(tpl) {
        Some(s) => s.to_string(),
        None => stylex_unimplemented!("Computed key is not a literal"),
      },
      expr if expr.is_literal() => match convert_lit_to_string(expr) {
        Some(s) => s,
        None => stylex_panic!("Computed property key must be a string or number literal."),
      },
      _ => stylex_unimplemented!("Computed key is not a literal"),
    }),
    PropName::PrivateName(_) => stylex_unimplemented!("Computed key is not a literal"),
  }
}

/// A key's authored name, owned and unquoted.
#[inline]
pub fn convert_key_value_to_str(key_value: &ObjectProperty<'_>) -> String {
  key_value_name(key_value).into_owned()
}

/// The key-value pairs of an object literal, as arena clones; panics on spreads and on
/// methods and accessors. A shorthand comes back as its key-value pair.
pub fn get_key_values_from_object<'a>(
  b: &AstBuilder<'a>,
  object: &ObjectExpression<'a>,
) -> Vec<&'a ObjectProperty<'a>> {
  use stylex_oxc_ast::allocator::GetAllocator;

  object
    .properties
    .iter()
    .map(|prop| match prop {
      ObjectPropertyKind::SpreadProperty(_) => stylex_unimplemented!("{}", SPREAD_NOT_SUPPORTED),
      ObjectPropertyKind::ObjectProperty(prop) => match prop_of(prop) {
        Prop::KeyValue(key_value) => alloc_keep(key_value, b.allocator()) as &ObjectProperty<'a>,
        Prop::Shorthand(_) => {
          let expanded = b
            .allocator()
            .alloc(clone_keep(prop.as_ref(), b.allocator()));
          expanded.shorthand = false;
          &*expanded
        },
        _ => stylex_panic!("{}", ILLEGAL_PROP_VALUE),
      },
    })
    .collect()
}

/// Extracts the initializer expression from a variable declarator.
///
/// # Panics
/// Via `stylex_panic!` when the declarator has no initializer (e.g. `let x;`).
pub fn get_expr_from_var_decl<'b, 'a>(var_decl: &'b VariableDeclarator<'a>) -> &'b Expression<'a> {
  match &var_decl.init {
    Some(var_decl_init) => var_decl_init,
    None => stylex_panic!("Variable declaration must be initialized with an expression."),
  }
}
