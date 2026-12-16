//! The driver. Parse, pass 1, pass 2, emit. Keep changes small (one dispatch line per new API).

use crate::fx::{HashMap, HashSet};

use crate::fx::IndexMap;
use oxc_allocator::Allocator;
use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use oxc_span::GetSpan;

use crate::css::{Injectable, Rule};
use crate::diagnostics::{self as err, Res, StxErr, bail};
use crate::emit::{Edits, Keep, StyleVar};
use crate::eval::Scope;
use crate::imports::build_scope;
use crate::options::Opts;
use crate::parse;
use crate::resolve::file_name_for_hashing;

pub struct Output {
  pub code: String,
  pub rules: Vec<(String, Injectable)>,
  /// Source map JSON, when asked for (emit).
  pub map: Option<String>,
  /// The edits as applied, in source offsets, when `Opts::edits` asks and they can be placed.
  pub edits: Option<Vec<crate::emit::Edit>>,
}

thread_local! {
  /// This thread's last arena, reset, so the next file reuses its memory.
  static ARENA: std::cell::RefCell<Option<Allocator>> = const { std::cell::RefCell::new(None) };
}

/// A reset arena larger than this is freed rather than kept for the next file.
const KEEP_ARENA_BYTES: usize = 4 << 20;

/// A transform's arena, reused from the thread unless nested, and put back reset at the end.
struct Arena(Option<Allocator>);

impl Arena {
  fn take() -> Arena {
    let kept = ARENA.try_with(|a| a.borrow_mut().take()).ok().flatten();
    Arena(Some(kept.unwrap_or_default()))
  }
}

impl std::ops::Deref for Arena {
  type Target = Allocator;
  fn deref(&self) -> &Allocator {
    self.0.as_ref().expect("arena present until drop")
  }
}

impl Drop for Arena {
  fn drop(&mut self) {
    if let Some(mut a) = self.0.take() {
      a.reset();
      if a.capacity() <= KEEP_ARENA_BYTES {
        let _ = ARENA.try_with(|slot| *slot.borrow_mut() = Some(a));
      }
    }
  }
}

pub fn transform(code: &str, opts: &Opts) -> Res<Output> {
  crate::fscache::scope(|| transform_file(code, opts))
}

fn transform_file(code: &str, opts: &Opts) -> Res<Output> {
  let mut clock = crate::stages::Clock::start();
  crate::emit::start_marks(opts.edits);
  let unchanged = || {
    Ok(Output {
      code: code.to_string(),
      rules: vec![],
      map: None,
      edits: None,
    })
  };
  let probe_sx = parse::no_stylex_marker(code, opts);
  if probe_sx && !parse::may_have_spaced_sx(code, opts) {
    return unchanged();
  }
  let allocator = Arena::take();
  // A comment can look like an sx prop. Don't surface parser errors for an unconfirmed match.
  let parsed = match parse::parse(&allocator, code, opts) {
    Err(_) if probe_sx => return unchanged(),
    result => result?,
  };
  clock.lap(crate::stages::PARSE);
  let program = &parsed.ret.program;
  let cx = Cx {
    code: parsed.code,
    opts,
    rules: vec![],
    injects: HashMap::default(),
    pre_hoists: HashMap::default(),
    uids: HashSet::default(),
    handled: HashSet::default(),
    header: String::new(),
    runtime_ns: None,
    edits: Edits::default(),
    atoms: Default::default(),
    type_refs: parsed.type_refs.clone(),
    uid_next: HashMap::default(),
    original: code,
    lowered: parsed.lowered.as_deref(),
    has_create_text: memchr::memmem::find(parsed.code.as_bytes(), b"create").is_some(),
    comments: &program.comments,
  };
  let mut scope = build_scope(program, opts);
  scope.code = parsed.code;
  clock.lap(crate::stages::SCOPE);
  if (scope.imports.is_empty() || probe_sx)
    && !opts.sx_prop_name.as_deref().is_some_and(|name| {
      // Preserve direct matches. A spaced assignment can also be an unrelated JS binding.
      memchr::memmem::find(code.as_bytes(), format!("{name}=").as_bytes()).is_some()
        || ((probe_sx || parse::may_have_spaced_sx(code, opts))
          && crate::api::props::first_sx_prop(program, name).is_some())
    })
    && memchr::memmem::find(code.as_bytes(), crate::api::atoms::ATOMS_SOURCE.as_bytes()).is_none()
  {
    if opts.rewrite_aliases {
      let out =
        crate::emit::rewrite_only(parsed.code, program, opts, code, parsed.lowered.as_deref());
      return parse::finish(Ok(out), &parsed, code);
    }
    return unchanged();
  }
  // Spans index `parsed.code`, which is lowered text when the file had Flow runtime syntax.
  let out = parse::finish(cx.run(program, scope, &mut clock), &parsed, code);
  clock.lap(crate::stages::EMIT);
  out
}

pub(crate) struct Cx<'c> {
  pub(crate) code: &'c str,
  pub(crate) opts: &'c Opts,
  pub(crate) rules: Vec<Rule>,
  /// Inject statements to insert before a top-level statement, keyed by its start.
  pub(crate) injects: HashMap<u32, String>,
  /// Hoisted constants that go before the injects at the same statement.
  pub(crate) pre_hoists: HashMap<u32, String>,
  pub(crate) uids: HashSet<String>,
  /// Starts of the StyleX calls pass 1 compiled.
  pub(crate) handled: HashSet<u32>,
  /// Imports to prepend (the sx runtime binding).
  pub(crate) header: String,
  pub(crate) runtime_ns: Option<String>,
  pub(crate) edits: Edits,
  /// Names used in Flow type positions. Babel counts them as references, so their styles stay.
  pub(crate) type_refs: Vec<String>,
  pub(crate) atoms: crate::api::atoms::Atoms,
  /// Whether the text holds `create` at all. Nested creates are skipped otherwise.
  pub(crate) has_create_text: bool,
  /// Per uid base, the attempt to resume from (taken names only grow).
  pub(crate) uid_next: HashMap<String, u32>,
  /// The source text, and the Flow lowering when `code` is lowered text. Emit maps through it.
  pub(crate) original: &'c str,
  pub(crate) lowered: Option<&'c [parse::Seg]>,
  /// The program's comments, in source order (spans index `code`).
  pub(crate) comments: &'c [oxc_ast::Comment],
}

impl<'c> Cx<'c> {
  pub(crate) fn run<'p, 'a>(
    mut self,
    program: &'p Program<'a>,
    mut scope: Scope<'p, 'a>,
    clock: &mut crate::stages::Clock,
  ) -> Res<Output> {
    let mut style_vars: IndexMap<String, StyleVar> = IndexMap::default();
    let file_hash_name = file_name_for_hashing(self.opts);

    // Pass 1: top-level StyleX declarations, in source order. Each API lives in `api/*`.
    for stmt in &program.body {
      let stmt_span = stmt.span();
      self.nested_creates_in(stmt, &scope)?;
      // A bare `create({...});` fails where Babel's traversal meets it, before later statements.
      if let Statement::ExpressionStatement(es) = stmt
        && let Some(e) = unbound_api_call(es, &scope)
      {
        return Err(e);
      }
      if let Statement::ExportDefaultDeclaration(e) = stmt
        && let Some(Expression::CallExpression(c)) = e
          .declaration
          .as_expression()
          .map(|e| e.without_parentheses())
        && scope.imports.api(&c.callee) == Some("create")
      {
        self.create_export_default(&scope, c, stmt_span.start)?;
      }
      let Some(decl) = crate::imports::var_declaration(stmt) else {
        continue;
      };
      let exported = matches!(stmt, Statement::ExportDeclaration(_));
      let single = decl.declarations.len() == 1;
      for v in &decl.declarations {
        let (init, in_sequence) = pass1_init(v, &scope);
        let (BindingPattern::BindingIdentifier(id), Some(Expression::CallExpression(c))) =
          (&v.id, init)
        else {
          continue;
        };
        let name = id.name.to_string();
        let Some(api) = scope.imports.api(&c.callee).map(String::from) else {
          continue;
        };
        self.handled.insert(c.span.start);
        // Babel does not prune styles under a Flow cast or through a sequence.
        let flow_cast =
          api == "create" && crate::api::create::flow_cast_follows(self.code, c.span.end);
        let exported = exported || in_sequence || scope.exported.contains(&name) || flow_cast;
        if !exported
          && matches!(
            api.as_str(),
            "defineVars"
              | "defineConsts"
              | "defineMarker"
              | "unstable_defineVarsNested"
              | "unstable_defineConstsNested"
          )
        {
          bail(&err::non_export(&api))
            .map_err(|e: StxErr| e.or_span((c.span.start, c.span.end)))?;
        }
        // host: errors without a span point at the call (keyframes: the declarator), as Babel's do.
        let frame = if api == "keyframes" { v.span } else { c.span };
        let r: Res<()> = (|| {
          let _: () = match api.as_str() {
            "create" => self.create_decl(
              &mut scope,
              &mut style_vars,
              c,
              name,
              exported,
              (single && !in_sequence).then_some(stmt_span),
              stmt_span.start,
              !in_sequence && !flow_cast,
            )?,
            "defineVars" => self.define_vars(
              &mut scope,
              c,
              name,
              stmt_span.start,
              file_hash_name.as_ref(),
            )?,
            "createTheme" => self.create_theme(&mut scope, c, name, stmt_span.start)?,
            "defineConsts" => self.define_consts(
              &mut scope,
              c,
              name,
              stmt_span.start,
              file_hash_name.as_ref(),
            )?,
            "defineMarker" => self.define_marker(
              &mut scope,
              c,
              name,
              stmt_span.start,
              file_hash_name.as_ref(),
            )?,
            "unstable_defineVarsNested" | "unstable_defineConstsNested" => self
              .define_vars_nested(
                &mut scope,
                c,
                name,
                stmt_span.start,
                file_hash_name.as_ref(),
                &api,
              )?,
            "unstable_createThemeNested" => {
              self.create_theme_nested(&mut scope, c, name, stmt_span.start, &api)?
            },
            "positionTry" | "viewTransitionClass" | "keyframes" => {
              let (value, rules) = match api.as_str() {
                "keyframes" => self.compile_keyframes(&scope, c)?,
                "positionTry" => self.compile_position_try(&scope, c, &api)?,
                _ => self.compile_view_transition_class(&scope, c, &api)?,
              };
              self.bind_name(&mut scope, c.span, name, value, rules, stmt_span.start);
            },
            _ => {},
          };
          Ok(())
        })();
        crate::diagnostics::at_call(frame, r)?;
      }
    }

    clock.lap(crate::stages::PASS1);
    self.atoms_pass(program, &mut scope)?;
    scope.imports.sx_ns = crate::api::props::new_sx_namespace(&scope, self.opts, program);
    // Pass 2: inline props/attrs/stylex() calls and record remaining style references.
    let mut v2 = Pass2 {
      cx: &mut self,
      scope: &scope,
      style_vars: &style_vars,
      style_calls: style_vars
        .values()
        .map(|sv| (sv.call.start, sv.call.end))
        .collect(),
      keep: HashMap::default(),
      error: None,
      stmt_start: 0,
      in_bail: 0,
      in_compiled: 0,
    };
    for stmt in &program.body {
      v2.stmt_start = stmt.span().start;
      v2.visit_statement(stmt);
    }
    let type_refs = std::mem::take(&mut v2.cx.type_refs);
    for name in type_refs {
      if v2.style_vars.contains_key(name.as_str()) {
        v2.keep.entry(name).or_default().all = true;
      }
    }
    if let Some(e) = v2.error {
      return Err(e);
    }
    let keep = std::mem::take(&mut v2.keep);
    clock.lap(crate::stages::PASS2);

    self.emit_styles(&style_vars, &keep);
    self.finish(program, &scope)
  }

  pub(crate) fn uid(&mut self, base: &str, taken: &dyn Fn(&str) -> bool) -> String {
    // Babel's `generateUid`. Strip `_` and trailing digits, then try `_x`, `_x2`..`_x9`, `_x0`...
    let base = format!(
      "_{}",
      base
        .trim_start_matches('_')
        .trim_end_matches(|c: char| c.is_ascii_digit())
    );
    let name = |i: u32| match i {
      0 => base.clone(),
      i => {
        let n = if i >= 11 {
          i - 1
        } else if i >= 9 {
          i - 9
        } else {
          i + 1
        };
        format!("{base}{n}")
      },
    };
    let mut i = self.uid_next.get(&base).copied().unwrap_or(0);
    let mut uid = name(i);
    while self.uids.contains(&uid) || taken(&uid) {
      i += 1;
      uid = name(i);
    }
    self.uid_next.insert(base.clone(), i + 1);
    self.uids.insert(uid.clone());
    uid
  }

  /// Adds `const <name> = <init>;` before the statement at `at`, with a fresh name. Returns it.
  pub(crate) fn hoist_const(&mut self, scope: &Scope, at: u32, base: &str, init: &str) -> String {
    let name = self.uid(base, &|n| {
      scope.consts.contains_key(n) || scope.declared.contains(n)
    });
    self
      .injects
      .entry(at)
      .or_default()
      .push_str(&format!("const {name} = {init};\n"));
    name
  }
}

pub(crate) struct Pass2<'x, 'c, 's, 'p, 'a> {
  pub(crate) cx: &'x mut Cx<'c>,
  pub(crate) scope: &'s Scope<'p, 'a>,
  pub(crate) style_vars: &'s IndexMap<String, StyleVar>,
  /// The spans of the calls in `style_vars`, so membership needs no scan per call.
  pub(crate) style_calls: HashSet<(u32, u32)>,
  pub(crate) keep: HashMap<String, Keep>,
  pub(crate) error: Option<StxErr>,
  pub(crate) stmt_start: u32,
  pub(crate) in_bail: u32,
  /// Inside a compiled StyleX call's arguments. Babel compiles those before visiting inner calls.
  pub(crate) in_compiled: u32,
}

impl Pass2<'_, '_, '_, '_, '_> {
  /// Records an error unless one is already recorded. Babel stops at its first throw.
  pub(crate) fn fail(&mut self, e: StxErr) {
    if self.error.is_none() {
      self.error = Some(e);
    }
  }
}

impl<'x, 'c, 's, 'p, 'a> Visit<'a> for Pass2<'x, 'c, 's, 'p, 'a> {
  fn visit_jsx_opening_element(&mut self, it: &JSXOpeningElement<'a>) {
    if self.sx_prop(it) {
      return;
    }
    walk::walk_jsx_opening_element(self, it);
  }

  fn visit_jsx_spread_attribute(&mut self, it: &JSXSpreadAttribute<'a>) {
    if self.props_spread(it) {
      return;
    }
    walk::walk_jsx_spread_attribute(self, it);
  }

  fn visit_variable_declarator(&mut self, d: &VariableDeclarator<'a>) {
    if self.hoist_nested_create(d) || self.nested_named_api(d) {
      return;
    }
    walk::walk_variable_declarator(self, d);
  }

  fn visit_expression_statement(&mut self, it: &ExpressionStatement<'a>) {
    if let Some(e) = unbound_api_call(it, self.scope) {
      self.fail(e);
      return;
    }
    walk::walk_expression_statement(self, it);
  }

  fn visit_call_expression(&mut self, c: &CallExpression<'a>) {
    if self.atom_call(c) {
      return;
    }
    if let Some(
      api @ ("defineVars"
      | "defineConsts"
      | "defineMarker"
      | "unstable_defineVarsNested"
      | "unstable_defineConstsNested"
      | "createTheme"
      | "unstable_createThemeNested"),
    ) = self.scope.imports.api(&c.callee)
      && !self.cx.handled.contains(&c.span.start)
    {
      self.fail(StxErr::new(
        err::unbound(api),
        Some((c.span.start, c.span.end)),
      ));
    }
    if self.default_marker(c) {
      return;
    }
    if self.in_compiled == 0
      && matches!(
        self.scope.imports.api(&c.callee),
        Some("props" | "attrs" | "default")
      )
      && let Some(span) = c
        .arguments
        .iter()
        .find_map(|a| a.as_expression().and_then(|e| self.marker_with_args(e)))
    {
      // Babel's defaultMarker visitor checks the call before props() reads it.
      self.fail(StxErr::new(err::arg_len("defaultMarker", 0), Some(span)));
      return;
    }
    if self.props_call(c) {
      return;
    }
    let compiled = self.cx.handled.contains(&c.span.start);
    self.in_compiled += u32::from(compiled);
    walk::walk_call_expression(self, c);
    self.in_compiled -= u32::from(compiled);
  }

  fn visit_member_expression(&mut self, it: &MemberExpression<'a>) {
    if self.atom_member(it) || self.track_member(it) {
      return;
    }
    walk::walk_member_expression(self, it);
  }

  fn visit_object_expression(&mut self, it: &ObjectExpression<'a>) {
    if !self.hoist_css_object(it) {
      walk::walk_object_expression(self, it);
    }
  }

  fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
    self.track_ident(it);
  }

  // Babel's `isReferencedIdentifier` is false for assignment targets, so they keep no styles.
  // `styles++` and `for (styles in x)` still count.
  fn visit_assignment_expression(&mut self, it: &AssignmentExpression<'a>) {
    if !matches!(it.left, AssignmentTarget::AssignmentTargetIdentifier(_)) {
      self.visit_assignment_target(&it.left);
    }
    self.visit_expression(&it.right);
  }

  fn visit_assignment_target_maybe_default(&mut self, it: &AssignmentTargetMaybeDefault<'a>) {
    match it {
      AssignmentTargetMaybeDefault::AssignmentTargetIdentifier(_) => {},
      AssignmentTargetMaybeDefault::AssignmentTargetWithDefault(d) => {
        if !matches!(d.binding, AssignmentTarget::AssignmentTargetIdentifier(_)) {
          self.visit_assignment_target(&d.binding);
        }
        self.visit_expression(&d.init);
      },
      _ => walk::walk_assignment_target_maybe_default(self, it),
    }
  }

  fn visit_assignment_target_rest(&mut self, it: &AssignmentTargetRest<'a>) {
    if !matches!(it.target, AssignmentTarget::AssignmentTargetIdentifier(_)) {
      self.visit_assignment_target(&it.target);
    }
  }

  fn visit_assignment_target_property_identifier(
    &mut self,
    it: &AssignmentTargetPropertyIdentifier<'a>,
  ) {
    if let Some(init) = &it.init {
      self.visit_expression(init);
    }
  }
}

/// A declarator's initializer and whether it is wrapped (a sequence, `as const`, `satisfies`).
/// Babel sees through wrappers but then keeps every style and never removes the statement.
fn pass1_init<'b, 'a>(
  v: &'b VariableDeclarator<'a>,
  scope: &Scope<'_, 'a>,
) -> (Option<&'b Expression<'a>>, bool) {
  match v.init.as_ref().map(|e| e.without_parentheses()) {
    Some(Expression::SequenceExpression(sq)) => {
      match sq.expressions.last().map(|e| e.without_parentheses()) {
        Some(last @ Expression::CallExpression(c))
          if scope.imports.api(&c.callee) == Some("create") =>
        {
          (Some(last), true)
        },
        _ => (None, false),
      }
    },
    Some(e) => match crate::api::create::create_under_ts(e, scope) {
      Some(call) => (Some(call), true),
      None => (Some(e), false),
    },
    None => (None, false),
  }
}

/// `create({...});` and the other APIs that must be bound to a variable, as a bare statement.
fn unbound_api_call(it: &ExpressionStatement<'_>, scope: &Scope<'_, '_>) -> Option<StxErr> {
  let Expression::CallExpression(c) = it.expression.without_parentheses() else {
    return None;
  };
  let api = scope.imports.api(&c.callee)?;
  matches!(
    api,
    "defineVars"
      | "defineConsts"
      | "defineMarker"
      | "create"
      | "createTheme"
      | "unstable_defineVarsNested"
      | "unstable_defineConstsNested"
      | "unstable_createThemeNested"
  )
  .then(|| StxErr::new(err::unbound(api), Some((c.span.start, c.span.end))))
}
