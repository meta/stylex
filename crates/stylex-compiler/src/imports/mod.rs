//! Import discovery and a binding table with Babel's scoping, violations and mutations.

use crate::fx::{HashMap, HashSet, IndexSet};
use std::path::PathBuf;

use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use oxc_syntax::operator::UnaryOperator;
use oxc_syntax::scope::ScopeFlags;

use crate::eval::Scope;
use crate::options::{ImportSource, Opts};
use crate::resolve::{file_path_resolver, is_theme_import, resolve_vars_import};

#[derive(Default)]
pub struct Imports {
  /// Locals bound to the StyleX namespace (`import * as stylex`, default imports, `{from, as}`).
  pub ns: IndexSet<String>,
  /// Named imports: local -> imported name.
  pub named: HashMap<String, String>,
  /// Locals bound to a `.stylex` file export: local -> (canonical file, export name).
  pub vars: HashMap<String, (String, String)>,
  /// `experimental_crossFileParsing` imports: local -> (absolute file, export name).
  pub files: HashMap<String, (PathBuf, String)>,
  /// The first import from a StyleX source, type-only ones included.
  pub any_source: Option<String>,
  /// `.stylex` import local -> (import declaration start, source literal span).
  pub var_sources: HashMap<String, (u32, (u32, u32))>,
  /// The namespace an `sx` prop adds when the file has none. Babel counts it for props() calls.
  pub sx_ns: Option<String>,
}

mod bindings;
mod identifiers;

pub use bindings::{BindKind, Binding, Bindings};
pub(crate) use identifiers::StylexRef;

impl Imports {
  pub fn is_empty(&self) -> bool {
    self.ns.is_empty() && self.named.is_empty()
  }
}

pub(crate) fn build_scope<'p, 'a>(program: &'p Program<'a>, opts: &Opts) -> Scope<'p, 'a> {
  let (declared, bindings) = bindings::collect(program);
  let mut imports = Imports::default();
  let mut consts = HashMap::default();
  let mut exported = HashSet::default();
  for stmt in &program.body {
    match stmt {
      Statement::ImportDeclaration(d) => read_import(d, opts, &mut imports),
      Statement::ExportNamedDeclaration(e) => {
        for sp in &e.specifiers {
          // `export { a as b }` is a renamed export, which Babel does not count.
          if sp.local.name() == sp.exported.name() {
            exported.insert(sp.local.name().to_string());
          }
        }
      },
      _ => {
        if let Some(d) = var_declaration(stmt) {
          read_declaration(d, opts, &bindings, &mut imports, &mut consts);
        }
      },
    }
  }
  Scope {
    imports,
    consts,
    values: HashMap::default(),
    declared,
    bindings,
    used_imports: Default::default(),
    exported,
    const_cache: Default::default(),
    protos: Default::default(),
    dyn_calls: Default::default(),
    code: "",
  }
}

/// One import declaration: StyleX namespace and named imports, and imports of theme files.
fn read_import(d: &ImportDeclaration, opts: &Opts, imports: &mut Imports) {
  let source = d.source.value.as_str().unwrap_or("");
  if imports.any_source.is_none()
    && opts.import_sources.iter().any(
      |s| matches!(s, ImportSource::Plain(p) | ImportSource::Named { from: p, .. } if p == source),
    )
  {
    imports.any_source = Some(source.to_string());
  }
  if d.import_kind.is_type() {
    return;
  }
  let mut matched_ns_as: Option<&str> = None;
  let mut plain = false;
  for s in &opts.import_sources {
    match s {
      ImportSource::Plain(p) if p == source => plain = true,
      ImportSource::Named { from, as_ } if from == source => matched_ns_as = Some(as_),
      _ => {},
    }
  }
  let Some(specs) = &d.specifiers else { return };
  if plain {
    for sp in specs {
      match sp {
        ImportDeclarationSpecifier::ImportNamespaceSpecifier(s) => {
          imports.ns.insert(s.local.name.to_string());
        },
        ImportDeclarationSpecifier::ImportDefaultSpecifier(s) => {
          imports.ns.insert(s.local.name.to_string());
        },
        ImportDeclarationSpecifier::ImportSpecifier(s) => {
          let imported = s.imported.name().to_string();
          if imported == "default" {
            imports.ns.insert(s.local.name.to_string());
          } else {
            imports.named.insert(s.local.name.to_string(), imported);
          }
        },
      }
    }
  } else if let Some(as_) = matched_ns_as {
    for sp in specs {
      if let ImportDeclarationSpecifier::ImportSpecifier(s) = sp
        && s.imported.name().as_str() == as_
      {
        imports.ns.insert(s.local.name.to_string());
      }
    }
  } else if let Some(file) = cross_file_path(source, opts) {
    bind_theme_imports(d, specs, file, &mut imports.files, &mut imports.var_sources);
  } else if let Some(file) = resolve_vars_import(source, opts) {
    bind_theme_imports(d, specs, file, &mut imports.vars, &mut imports.var_sources);
  }
}

/// One top-level variable declaration: `require` of a StyleX source, and constants.
fn read_declaration<'p, 'a>(
  d: &'p VariableDeclaration<'a>,
  opts: &Opts,
  bindings: &Bindings,
  imports: &mut Imports,
  consts: &mut HashMap<String, &'p Expression<'a>>,
) {
  for v in &d.declarations {
    // Babel's `readRequires`. `require('<source>')` with exactly one string argument.
    let stylex_require = matches!(v.init.as_ref().map(Expression::without_parentheses), Some(Expression::CallExpression(c))
    if matches!(c.callee.without_parentheses(), Expression::Identifier(r) if r.name == "require" && !bindings.is_bound("require", r.span.start))
      && c.arguments.len() == 1
      && matches!(c.arguments[0].as_expression(), Some(Expression::StringLiteral(s))
        if opts.import_sources.iter().any(|i| match i {
          ImportSource::Plain(p) => s.value.as_str() == Some(p.as_str()),
          ImportSource::Named { from, .. } => s.value.as_str() == Some(from.as_str()),
        })));
    match (&v.id, &v.init) {
      // `const stylex = require('stylex')`
      (BindingPattern::BindingIdentifier(id), Some(_)) if stylex_require => {
        imports.ns.insert(id.name.to_string());
      },
      // `const { create, props: p } = require('stylex')`, plain `key: name` only, as Babel.
      (BindingPattern::ObjectPattern(o), Some(_)) if stylex_require => {
        for prop in &o.properties {
          if prop.computed {
            continue;
          }
          if let PropertyKey::StaticIdentifier(key) = &prop.key
            && let BindingPattern::BindingIdentifier(local) = &prop.value
          {
            imports
              .named
              .insert(local.name.to_string(), key.name.to_string());
          }
        }
      },
      (BindingPattern::BindingIdentifier(id), Some(init)) => {
        consts.insert(id.name.to_string(), init);
      },
      _ => {},
    }
  }
}

/// Binds each named import of a theme file and records the declaration and source spans.
fn bind_theme_imports<F: Clone>(
  d: &ImportDeclaration,
  specs: &[ImportDeclarationSpecifier],
  file: F,
  names: &mut HashMap<String, (F, String)>,
  var_sources: &mut HashMap<String, (u32, (u32, u32))>,
) {
  for sp in specs {
    if let ImportDeclarationSpecifier::ImportSpecifier(s) = sp {
      names.insert(
        s.local.name.to_string(),
        (file.clone(), s.imported.name().to_string()),
      );
      var_sources.insert(
        s.local.name.to_string(),
        (d.span.start, (d.source.span.start, d.source.span.end)),
      );
    }
  }
}

/// The variable declaration of a statement, exported (`export const`) or not.
pub(crate) fn var_declaration<'s, 'a>(
  stmt: &'s Statement<'a>,
) -> Option<&'s VariableDeclaration<'a>> {
  match stmt {
    Statement::VariableDeclaration(d) => Some(d),
    Statement::ExportDeclaration(e) => match &e.declaration {
      Declaration::VariableDeclaration(d) => Some(d),
      _ => None,
    },
    _ => None,
  }
}

/// Babel's `['filePath', path]` resolution for `experimental_crossFileParsing`.
fn cross_file_path(source: &str, opts: &Opts) -> Option<PathBuf> {
  let mr = opts.module_resolution.as_ref()?;
  if mr.kind != "experimental_crossFileParsing" {
    return None;
  }
  let ext = &mr.theme_file_extension;
  if !is_theme_import(source, ext) {
    return None;
  }
  let filename = opts.filename.as_ref()?;
  file_path_resolver(source, filename, &opts.aliases, mr.root_dir.as_deref())
}
