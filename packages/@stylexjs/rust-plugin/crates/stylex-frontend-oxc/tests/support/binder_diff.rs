//! Differential check of `stylex_frontend_oxc::bind::Binder` against SWC's
//! `resolver`, shared by `examples/binder_diff.rs` and `tests/binder.rs`.
//!
//! Both front ends parse the same text. SWC's side runs the resolver the way
//! the root does; the oxc side builds a `Binder` and reads it the way the
//! lowering does (one call per oxc node), after lowering and completing its
//! namespace lookup when it needs one (`lower_bound`, as `parse_module`
//! does). Items are matched by source offset:
//! every SWC `Ident` (by its start) and every node that carries a scope
//! context (`BlockStmt` by its `{`, `Function`/`Constructor` by their body,
//! `ArrowExpr` and `SwitchStmt` by their start). The two context partitions
//! over the matched items must be equal, with empty, unresolved and top-level
//! contexts in the same places.

#![allow(dead_code)]

use std::collections::HashMap;
use std::time::{Duration, Instant};

use oxc_allocator::Allocator;
use oxc_ast::ast as oxc;
use oxc_ast_visit::{Visit as OxcVisit, walk};
use stylex_frontend_oxc::Dialect;
use stylex_frontend_oxc::bind::Binder;
use swc_core::common::{
  FileName, GLOBALS, Globals, Mark, SourceMap, Spanned, SyntaxContext, sync::Lrc,
};
use swc_core::ecma::ast as swc;
use swc_core::ecma::transforms::base::resolver;
use swc_core::ecma::visit::{Visit, VisitMutWith, VisitWith};
use swc_ecma_parser::{EsSyntax, FlowSyntax, Parser, StringInput, Syntax, TsSyntax, lexer::Lexer};

/// The root's `syntax_for_filename` after `supported_syntax`.
pub fn swc_syntax(path: &str) -> Syntax {
  if [".ts", ".tsx", ".mts", ".cts"]
    .iter()
    .any(|e| path.ends_with(e))
  {
    Syntax::Typescript(TsSyntax {
      tsx: path.ends_with(".tsx"),
      decorators: true,
      ..Default::default()
    })
  } else {
    Syntax::Flow(FlowSyntax {
      jsx: true,
      all: true,
      decorators: true,
      enums: true,
      components: true,
      ..Default::default()
    })
  }
}

/// Plain JavaScript (for snippets written as such).
pub fn es_syntax() -> Syntax {
  Syntax::Es(EsSyntax {
    jsx: true,
    decorators: true,
    decorators_before_export: true,
    explicit_resource_management: true,
    ..Default::default()
  })
}

pub fn oxc_source_type(path: &str) -> oxc_span::SourceType {
  let base = if path.ends_with(".tsx") {
    oxc_span::SourceType::tsx()
  } else if [".ts", ".mts", ".cts"].iter().any(|e| path.ends_with(e)) {
    oxc_span::SourceType::ts()
  } else {
    oxc_span::SourceType::jsx()
  };
  base.with_module(true)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum NodeKind {
  Block,
  Function,
  Arrow,
  Switch,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Item {
  Ident(u32, String),
  Node(NodeKind, u32),
}

impl Item {
  pub fn offset(&self) -> u32 {
    match self {
      Item::Ident(o, _) | Item::Node(_, o) => *o,
    }
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
  Empty,
  Unresolved,
  TopLevel,
  Scope,
}

#[derive(Debug)]
pub struct Mismatch {
  pub item: Item,
  pub what: String,
}

#[derive(Default, Debug)]
pub struct Timings {
  pub swc_resolver: Duration,
  pub oxc_semantic: Duration,
  pub oxc_binder: Duration,
}

#[derive(Debug)]
pub struct Compared {
  pub items: usize,
  pub idents: usize,
  pub nodes: usize,
  pub mismatches: Vec<Mismatch>,
  /// SWC items with no oxc node at that offset.
  pub unmatched: Vec<Item>,
  /// The binder ran SWC's TypeScript namespace pass.
  pub namespace_lookup: bool,
  pub timings: Timings,
  /// Binding-level (name, context) classes that differ when the oxc side is
  /// `oxc_semantic` symbols instead of the binder (`None` unless asked).
  pub semantic_mismatches: Option<usize>,
  /// Matched items per SWC role: empty, unresolved, top level, other scope.
  pub roles: [usize; 4],
}

#[derive(Debug)]
pub enum Outcome {
  SwcError(String),
  OxcError(String),
  Compared(Compared),
}

#[derive(Clone, Copy, Default)]
pub struct Options {
  /// Repeat each timed step and keep the fastest run (0 = do not time).
  pub repeat: usize,
  /// Also compare `oxc_semantic`'s symbol partition (baseline).
  pub semantic_baseline: bool,
  /// Build the binder with this `typescript` flag instead of SWC's (to check
  /// that the comparison catches a wrong binder).
  pub binder_typescript: Option<bool>,
  /// Leave out the binder's namespace pass (to check that a case needs it).
  pub skip_namespace_lookup: bool,
}

// ----- SWC side -----

struct SwcItems {
  base: u32,
  items: Vec<(Item, SyntaxContext)>,
  /// Other nodes with a `ctxt` field the resolver set (the lowering leaves
  /// them empty).
  other_set: Vec<(String, u32)>,
}

impl SwcItems {
  fn other(&mut self, kind: &str, lo: u32, ctxt: SyntaxContext) {
    if ctxt != SyntaxContext::empty() {
      self.other_set.push((kind.to_owned(), lo - self.base));
    }
  }
}

impl Visit for SwcItems {
  fn visit_class(&mut self, n: &swc::Class) {
    self.other("Class", n.span.lo.0, n.ctxt);
    n.visit_children_with(self);
  }
  fn visit_private_prop(&mut self, n: &swc::PrivateProp) {
    self.other("PrivateProp", n.span.lo.0, n.ctxt);
    n.visit_children_with(self);
  }
  fn visit_var_decl(&mut self, n: &swc::VarDecl) {
    self.other("VarDecl", n.span.lo.0, n.ctxt);
    n.visit_children_with(self);
  }
  fn visit_call_expr(&mut self, n: &swc::CallExpr) {
    self.other("CallExpr", n.span.lo.0, n.ctxt);
    n.visit_children_with(self);
  }
  fn visit_new_expr(&mut self, n: &swc::NewExpr) {
    self.other("NewExpr", n.span.lo.0, n.ctxt);
    n.visit_children_with(self);
  }
  fn visit_tagged_tpl(&mut self, n: &swc::TaggedTpl) {
    self.other("TaggedTpl", n.span.lo.0, n.ctxt);
    n.visit_children_with(self);
  }
  fn visit_opt_call(&mut self, n: &swc::OptCall) {
    self.other("OptCall", n.span.lo.0, n.ctxt);
    n.visit_children_with(self);
  }
  fn visit_ident(&mut self, i: &swc::Ident) {
    self.items.push((
      Item::Ident(i.span.lo.0 - self.base, i.sym.to_string()),
      i.ctxt,
    ));
  }
  fn visit_block_stmt(&mut self, b: &swc::BlockStmt) {
    self
      .items
      .push((Item::Node(NodeKind::Block, b.span.lo.0 - self.base), b.ctxt));
    b.visit_children_with(self);
  }
  fn visit_function(&mut self, f: &swc::Function) {
    if let Some(body) = &f.body {
      self.items.push((
        Item::Node(NodeKind::Function, body.span.lo.0 - self.base),
        f.ctxt,
      ));
    }
    f.visit_children_with(self);
  }
  fn visit_constructor(&mut self, c: &swc::Constructor) {
    if let Some(body) = &c.body {
      self.items.push((
        Item::Node(NodeKind::Function, body.span.lo.0 - self.base),
        c.ctxt,
      ));
    }
    c.visit_children_with(self);
  }
  fn visit_arrow_expr(&mut self, a: &swc::ArrowExpr) {
    self
      .items
      .push((Item::Node(NodeKind::Arrow, a.span.lo.0 - self.base), a.ctxt));
    a.visit_children_with(self);
  }
  fn visit_switch_stmt(&mut self, s: &swc::SwitchStmt) {
    self.items.push((
      Item::Node(NodeKind::Switch, s.span.lo.0 - self.base),
      s.body_ctxt,
    ));
    s.visit_children_with(self);
  }
}

fn swc_parse(path: &str, src: &str, syntax: Syntax) -> Result<(swc::Module, u32), String> {
  let cm: Lrc<SourceMap> = Default::default();
  let fm = cm.new_source_file(Lrc::new(FileName::Custom(path.into())), src.to_owned());
  let lexer = Lexer::new(
    syntax,
    swc_core::ecma::ast::EsVersion::Es2022,
    StringInput::from(&*fm),
    None,
  );
  let mut parser = Parser::new_from(lexer);
  let module = parser
    .parse_module()
    .map_err(|e| format!("{:?}", e.kind()))?;
  if let Some(e) = parser.take_errors().into_iter().next() {
    return Err(format!("{:?}", e.kind()));
  }
  Ok((module, fm.start_pos.0))
}

// ----- oxc side -----

struct OxcItems<'b> {
  binder: &'b Binder,
  src: &'b str,
  /// offset -> (priority, ctxt): bindings and references win over names.
  idents: HashMap<u32, (u8, SyntaxContext)>,
  nodes: HashMap<(NodeKind, u32), SyntaxContext>,
}

impl OxcItems<'_> {
  fn put(&mut self, start: u32, prio: u8, ctxt: SyntaxContext) {
    match self.idents.get(&start) {
      Some((p, _)) if *p >= prio => {},
      _ => {
        self.idents.insert(start, (prio, ctxt));
      },
    }
  }
}

impl<'a> OxcVisit<'a> for OxcItems<'_> {
  fn visit_binding_identifier(&mut self, it: &oxc::BindingIdentifier<'a>) {
    self.put(it.span.start, 2, self.binder.binding(it));
  }
  fn visit_identifier_reference(&mut self, it: &oxc::IdentifierReference<'a>) {
    self.put(it.span.start, 2, self.binder.reference(it));
  }
  fn visit_identifier_name(&mut self, it: &oxc::IdentifierName<'a>) {
    self.put(it.span.start, 1, self.binder.name(it.span));
  }
  fn visit_label_identifier(&mut self, it: &oxc::LabelIdentifier<'a>) {
    // The lowering gives labels `ctxt()`: empty.
    self.put(it.span.start, 1, SyntaxContext::empty());
  }
  fn visit_jsx_identifier(&mut self, it: &oxc::JSXIdentifier<'a>) {
    self.put(it.span.start, 1, self.binder.name(it.span));
  }
  fn visit_this_expression(&mut self, it: &oxc::ThisExpression) {
    self.put(it.span.start, 1, self.binder.name(it.span));
  }
  fn visit_ts_index_signature_name(&mut self, it: &oxc::TSIndexSignatureName<'a>) {
    self.put(it.span.start, 1, self.binder.name(it.span));
    walk::walk_ts_index_signature_name(self, it);
  }
  fn visit_ts_this_parameter(&mut self, it: &oxc::TSThisParameter<'a>) {
    self.put(it.this_span.start, 1, self.binder.name(it.this_span));
    walk::walk_ts_this_parameter(self, it);
  }
  fn visit_ts_global_declaration(&mut self, it: &oxc::TSGlobalDeclaration<'a>) {
    self.put(it.global_span.start, 1, self.binder.name(it.global_span));
    walk::walk_ts_global_declaration(self, it);
  }
  fn visit_block_statement(&mut self, it: &oxc::BlockStatement<'a>) {
    self
      .nodes
      .insert((NodeKind::Block, it.span.start), self.binder.block(it));
    walk::walk_block_statement(self, it);
  }
  fn visit_static_block(&mut self, it: &oxc::StaticBlock<'a>) {
    let brace = it.span.start + self.src[it.span.start as usize..].find('{').unwrap_or(0) as u32;
    self
      .nodes
      .insert((NodeKind::Block, brace), self.binder.static_block(it));
    walk::walk_static_block(self, it);
  }
  fn visit_function(&mut self, it: &oxc::Function<'a>, flags: oxc_syntax::scope::ScopeFlags) {
    if let Some(body) = &it.body {
      self.nodes.insert(
        (NodeKind::Function, body.span.start),
        self.binder.function(it),
      );
    }
    walk::walk_function(self, it, flags);
  }
  fn visit_arrow_function_expression(&mut self, it: &oxc::ArrowFunctionExpression<'a>) {
    self
      .nodes
      .insert((NodeKind::Arrow, it.span.start), self.binder.arrow(it));
    walk::walk_arrow_function_expression(self, it);
  }
  fn visit_switch_statement(&mut self, it: &oxc::SwitchStatement<'a>) {
    self.nodes.insert(
      (NodeKind::Switch, it.span.start),
      self.binder.switch_body(it),
    );
    walk::walk_switch_statement(self, it);
  }
}

/// `oxc_semantic` classes at binding level: a symbol, or an unresolved name.
struct SemanticItems<'s> {
  scoping: &'s oxc_semantic::Scoping,
  classes: HashMap<u32, String>,
}

impl<'a> OxcVisit<'a> for SemanticItems<'_> {
  fn visit_binding_identifier(&mut self, it: &oxc::BindingIdentifier<'a>) {
    if let Some(symbol) = it.symbol_id.get() {
      self
        .classes
        .insert(it.span.start, format!("s{}", symbol.index()));
    }
  }
  fn visit_identifier_reference(&mut self, it: &oxc::IdentifierReference<'a>) {
    if let Some(reference) = it.reference_id.get() {
      let class = match self.scoping.get_reference(reference).symbol_id() {
        Some(symbol) => format!("s{}", symbol.index()),
        None => format!("u:{}", it.name),
      };
      self.classes.insert(it.span.start, class);
    }
  }
}

fn time<T>(repeat: usize, mut op: impl FnMut() -> T) -> (T, Duration) {
  let mut best = Duration::MAX;
  let mut out = None;
  for _ in 0..repeat.max(1) {
    let start = Instant::now();
    let value = op();
    best = best.min(start.elapsed());
    out = Some(value);
  }
  (out.expect("ran once"), best)
}

/// Compares the binder with SWC's resolver on one source.
pub fn compare(path: &str, src: &str, syntax: Syntax, opts: Options) -> Outcome {
  let typescript = matches!(syntax, Syntax::Typescript(_));
  let (module, base) = match swc_parse(path, src, syntax) {
    Ok(parsed) => parsed,
    Err(e) => return Outcome::SwcError(e),
  };

  let allocator = Allocator::default();
  let source_type = if typescript {
    oxc_source_type(path)
  } else {
    oxc_span::SourceType::jsx().with_module(true)
  };
  let ret = oxc_parser::Parser::new(&allocator, src, source_type)
    .with_options(oxc_parser::ParseOptions {
      preserve_parens: true,
      ..Default::default()
    })
    .with_config(oxc_parser::config::TokensParserConfig)
    .parse();
  let dialect = if !typescript {
    Dialect::JavaScript
  } else if source_type.is_jsx() {
    Dialect::Tsx
  } else {
    Dialect::TypeScript
  };
  if let Some(e) = ret.diagnostics.first() {
    return Outcome::OxcError(e.message.to_string());
  }
  let program = ret.program;

  GLOBALS.set(&Globals::new(), || {
    let mut timings = Timings::default();

    // SWC.
    let unresolved_mark = Mark::new();
    let top_level_mark = Mark::new();
    let mut best = Duration::MAX;
    let mut resolved = None;
    for _ in 0..opts.repeat.max(1) {
      let mut m = module.clone();
      let start = Instant::now();
      m.visit_mut_with(&mut resolver(unresolved_mark, top_level_mark, typescript));
      best = best.min(start.elapsed());
      resolved = Some(m);
    }
    if opts.repeat > 0 {
      timings.swc_resolver = best;
    }
    let resolved = resolved.expect("resolved once");
    let mut swc_items = SwcItems {
      base,
      items: Vec::new(),
      other_set: Vec::new(),
    };
    resolved.visit_with(&mut swc_items);
    let mut mismatches = Vec::new();
    for (kind, offset) in &swc_items.other_set {
      mismatches.push(Mismatch {
        item: Item::Node(NodeKind::Block, *offset),
        what: format!("SWC set the context of a {kind}"),
      });
    }
    let swc_role = |c: SyntaxContext| {
      if c == SyntaxContext::empty() {
        Role::Empty
      } else if c == SyntaxContext::empty().apply_mark(unresolved_mark) {
        Role::Unresolved
      } else if c == SyntaxContext::empty().apply_mark(top_level_mark) {
        Role::TopLevel
      } else {
        Role::Scope
      }
    };

    // oxc.
    let o_unresolved = Mark::new();
    let o_top_level = Mark::new();
    let (mut binder, binder_time) = time(opts.repeat, || {
      Binder::new(
        &program,
        o_unresolved,
        o_top_level,
        opts.binder_typescript.unwrap_or(typescript),
      )
    });
    let namespace_lookup = binder.needs_namespace_lookup();
    if namespace_lookup && !opts.skip_namespace_lookup {
      // Any nonzero base: `BytePos(0)` is the dummy position.
      if let Err(e) =
        stylex_frontend_oxc::lower_bound(&program, &ret.tokens, 1, dialect, &mut binder)
      {
        return Outcome::OxcError(e.message);
      }
    }
    if opts.repeat > 0 {
      timings.oxc_binder = binder_time;
      let (_, semantic_time) = time(opts.repeat, || {
        oxc_semantic::SemanticBuilder::new()
          .build(&program)
          .semantic
          .into_scoping()
      });
      timings.oxc_semantic = semantic_time;
    }
    let oxc_role = |c: SyntaxContext| {
      if c == SyntaxContext::empty() {
        Role::Empty
      } else if c == SyntaxContext::empty().apply_mark(o_unresolved) {
        Role::Unresolved
      } else if c == SyntaxContext::empty().apply_mark(o_top_level) {
        Role::TopLevel
      } else {
        Role::Scope
      }
    };
    let mut oxc_items = OxcItems {
      binder: &binder,
      src,
      idents: HashMap::new(),
      nodes: HashMap::new(),
    };
    oxc_items.visit_program(&program);

    // Compare.
    let mut s2o: HashMap<SyntaxContext, (SyntaxContext, Item)> = HashMap::new();
    let mut o2s: HashMap<SyntaxContext, (SyntaxContext, Item)> = HashMap::new();
    let mut unmatched = Vec::new();
    let (mut idents, mut nodes) = (0, 0);
    let mut roles = [0usize; 4];
    for (item, sc) in &swc_items.items {
      let oc = match item {
        Item::Ident(o, _) => oxc_items.idents.get(o).map(|(_, c)| *c),
        Item::Node(k, o) => oxc_items.nodes.get(&(*k, *o)).copied(),
      };
      let Some(oc) = oc else {
        unmatched.push(item.clone());
        continue;
      };
      match item {
        Item::Ident(..) => idents += 1,
        Item::Node(..) => nodes += 1,
      }
      let (sr, or) = (swc_role(*sc), oxc_role(oc));
      roles[sr as usize] += 1;
      if sr != or {
        mismatches.push(Mismatch {
          item: item.clone(),
          what: format!("role: swc {sr:?}, oxc {or:?}"),
        });
        continue;
      }
      if sr == Role::Empty {
        continue;
      }
      match s2o.get(sc) {
        Some((prev, first)) if *prev != oc => {
          mismatches.push(Mismatch {
            item: item.clone(),
            what: format!("split: same swc context as {first:?}, different oxc context"),
          });
          continue;
        },
        Some(_) => {},
        None => {
          s2o.insert(*sc, (oc, item.clone()));
        },
      }
      match o2s.get(&oc) {
        Some((prev, first)) if prev != sc => {
          mismatches.push(Mismatch {
            item: item.clone(),
            what: format!("merge: same oxc context as {first:?}, different swc context"),
          });
        },
        Some(_) => {},
        None => {
          o2s.insert(oc, (*sc, item.clone()));
        },
      }
    }

    let semantic_mismatches = opts.semantic_baseline.then(|| {
      let scoping = oxc_semantic::SemanticBuilder::new()
        .build(&program)
        .semantic
        .into_scoping();
      let mut sem = SemanticItems {
        scoping: &scoping,
        classes: HashMap::new(),
      };
      sem.visit_program(&program);
      let mut s2o: HashMap<(String, SyntaxContext), String> = HashMap::new();
      let mut o2s: HashMap<String, (String, SyntaxContext)> = HashMap::new();
      let mut count = 0;
      for (item, sc) in &swc_items.items {
        let Item::Ident(o, sym) = item else { continue };
        let Some(class) = sem.classes.get(o) else {
          continue;
        };
        let key = (sym.clone(), *sc);
        let bad_s = s2o.get(&key).is_some_and(|c| c != class);
        let bad_o = o2s.get(class).is_some_and(|k| *k != key);
        let bad_role = (swc_role(*sc) == Role::Unresolved) != class.starts_with("u:");
        if bad_s || bad_o || bad_role {
          count += 1;
        }
        s2o.entry(key.clone()).or_insert_with(|| class.clone());
        o2s.entry(class.clone()).or_insert(key);
      }
      count
    });

    Outcome::Compared(Compared {
      items: idents + nodes,
      idents,
      nodes,
      mismatches,
      unmatched,
      namespace_lookup,
      timings,
      semantic_mismatches,
      roles,
    })
  })
}

/// 1-based line and column of a byte offset.
pub fn line_col(src: &str, offset: u32) -> (usize, usize) {
  let before = &src[..(offset as usize).min(src.len())];
  let line = before.matches('\n').count() + 1;
  let col = before.len() - before.rfind('\n').map_or(0, |i| i + 1) + 1;
  (line, col)
}

pub fn span_of<T: Spanned>(node: &T) -> swc_core::common::Span {
  node.span()
}
