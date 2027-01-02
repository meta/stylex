//! Evaluate local bindings, aliases and imported values.

use super::*;

/// What Babel's `path.resolve()` returns for an identifier.
enum Resolved<'p, 'a> {
  /// An expression to evaluate (an initializer, or an identifier the chain stopped at).
  Expr(&'p Expression<'a>),
  /// A top-level name whose StyleX call the transform already compiled.
  Value(String),
  /// A path without a node (`let x;`).
  NoNode,
  /// A node evaluation refuses, with Babel's type name and its span.
  Node(&'static str, (u32, u32)),
}

impl<'s, 'p, 'a> Eval<'s, 'p, 'a> {
  fn env_obj(&self) -> Val {
    self.opts.env.clone()
  }

  pub(super) fn ident(&mut self, id: &IdentifierReference<'a>) -> Res<Option<Val>> {
    self.ident_at(id.name.as_str(), id.span)
  }

  fn local(&self, name: &str, pos: u32) -> Option<&Val> {
    if self.locals.is_empty() {
      return None;
    }
    let decl = self.scope.bindings.lookup(name, pos)?.decl.0;
    self.locals.iter().rev().find_map(|frame| frame.get(&decl))
  }

  pub(super) fn ident_at(&mut self, name: &str, span: oxc_span::Span) -> Res<Option<Val>> {
    let pos = span.start;
    let here = Some(sp(span));
    if let Some(v) = self.local(name, pos) {
      return Ok(Some(v.clone()));
    }
    match self.scope.stylex_ident(name, pos, 0) {
      Some(crate::imports::StylexRef::Api("env")) => return Ok(Some(self.env_obj())),
      Some(crate::imports::StylexRef::Namespace) => {
        let mut o = Obj::default();
        o.insert("env".into(), self.env_obj());
        return Ok(Some(Val::Obj(o.into())));
      },
      _ => {},
    }
    let Some(b) = self.scope.bindings.lookup(name, pos) else {
      if let Some(outer) = self.outer.as_mut() {
        let (v, d) = outer(name)?;
        if self.deopt.is_none() {
          self.deopt = d;
        }
        return Ok(v);
      }
      if self.shadowed.contains(name) {
        return self.fail(unsupported_expression("Identifier"), here);
      }
      return match name {
        "undefined" => Ok(Some(Val::Undefined)),
        "Infinity" => Ok(Some(Val::Num(f64::INFINITY))),
        "NaN" => Ok(Some(Val::Num(f64::NAN))),
        _ => self.fail(UNDEFINED_CONST, here),
      };
    };
    let b = b.clone();
    let top_level = b.scope == (0, u32::MAX);
    // Babel checks the binding first, so a mutated compiled `create` object does not evaluate.
    if top_level && (b.violated || b.mutated) && self.scope.values.contains_key(name) {
      return self.fail(NON_CONSTANT, Some(b.decl));
    }
    if top_level
      && let Some(reads) = &self.var_reads
      && reads.group.1 == name
    {
      return Ok(Some(Val::VarsProxy(reads.group.clone())));
    }
    // Values the transform computed for top-level names (compiled `create` objects...).
    if top_level && let Some(v) = self.scope.values.get(name) {
      return Ok(Some(v.clone()));
    }
    match b.kind {
      BindKind::ImportNamed if !self.disable_imports => {
        if let Some((file, export)) = self.scope.imports.vars.get(name) {
          if let Some(src) = self.scope.imports.var_sources.get(name) {
            self.scope.used_imports.borrow_mut().insert(*src);
          }
          return Ok(Some(Val::VarsProxy(std::rc::Rc::new((
            file.clone(),
            export.clone(),
          )))));
        }
        if let Some((path, export)) = self.scope.imports.files.get(name) {
          let (path, export) = (path.clone(), export.clone());
          return self.import_file(name, &path, &export, b.decl);
        }
        return self.fail(IMPORT_PATH_RESOLUTION_ERROR, Some(b.decl));
      },
      BindKind::ImportDefault => return self.fail(IMPORT_FILE_EVAL_ERROR, Some(b.decl)),
      _ => {},
    }
    if b.violated || b.mutated {
      return self.fail(NON_CONSTANT, Some(b.decl));
    }
    if pos < b.decl.1 {
      return self.fail(USED_BEFORE_DECLARATION, Some(b.decl));
    }
    if matches!(name, "undefined" | "Infinity" | "NaN") {
      return self.fail(UNINITIALIZED_CONST, Some(b.decl));
    }
    let mut visited = vec![];
    match self.resolve_ident(name, sp(span), &mut visited) {
      // `path.resolve()` came back to the identifier itself.
      None => self.fail(UNDEFINED_CONST, here),
      Some(Resolved::Expr(init)) => {
        if let Expression::Identifier(other) = init
          && other.span == span
        {
          return self.fail(UNDEFINED_CONST, here);
        }
        let key = init.span().start;
        if self.resolving.contains(&key) {
          return self.fail("Currently evaluating", Some(sp(init.span())));
        }
        if let Some(v) = self.seen.get(&key) {
          return Ok(Some(v.clone()));
        }
        // Closure arguments can change what an initializer means, so only share
        // primitive results across calls when there are no parameters in scope.
        let cache_key = (key, self.api, self.disable_imports);
        // Re-evaluate shared initializers to record each variable's own dependencies.
        let cacheable = self.locals.is_empty() && self.var_reads.is_none();
        if cacheable && let Some(v) = self.scope.const_cache.borrow().get(&cache_key) {
          return Ok(Some(v.clone()));
        }
        let side = self.side.len();
        let failed = self.failed.len();
        self.resolving.push(key);
        // A call here is a declarator's whole initializer, maybe in parentheses (not a cast).
        let call = self
          .last_init
          .get()
          .and_then(|e| whole_call(e, self.scope.code))
          .filter(|c| c.span == init.span())
          .map(|c| c.span);
        let outer = std::mem::replace(&mut self.binding_call, call);
        let r = self.eval(init);
        self.binding_call = outer;
        self.resolving.pop();
        // A value that met a failure is not cached. Babel records the failure again on each read.
        if self.side.len() == side
          && self.failed.len() == failed
          && let Ok(Some(v)) = &r
        {
          if cacheable && v.is_primitive() {
            self
              .scope
              .const_cache
              .borrow_mut()
              .insert(cache_key, v.clone());
          } else {
            self.seen.insert(key, v.clone());
          }
        }
        r
      },
      Some(Resolved::Value(n)) => Ok(self.scope.values.get(&n).cloned()),
      Some(Resolved::NoNode) => self.fail(PATH_WITHOUT_NODE, None),
      Some(Resolved::Node(ty, span)) => {
        // Babel leaves a failed node in `seen`, so the next read is `Currently evaluating`.
        if self.failed.contains(&span) {
          return self.fail("Currently evaluating", Some(span));
        }
        self.failed.push(span);
        self.fail(unsupported_expression(ty), Some(span))
      },
    }
  }

  /// Babel's `_resolve` for an identifier. `None` is `_resolve` returning `undefined`.
  fn resolve_ident(
    &self,
    name: &str,
    at: (u32, u32),
    visited: &mut Vec<(u32, u32, u8)>,
  ) -> Option<Resolved<'p, 'a>> {
    if visited.contains(&(at.0, at.1, 0)) {
      return None;
    }
    visited.push((at.0, at.1, 0));
    let b = self.scope.bindings.lookup(name, at.0)?;
    if b.violated {
      return None;
    }
    if b.scope == (0, u32::MAX) && self.scope.values.contains_key(name) {
      // Babel has already replaced the StyleX call with its compiled object.
      return Some(Resolved::Value(name.to_string()));
    }
    let ret = match b.kind {
      BindKind::ImportNamed
      | BindKind::ImportDefault
      | BindKind::ImportNamespace
      | BindKind::Unresolvable => {
        return None;
      },
      BindKind::Var(Some(init)) => {
        if visited.contains(&(b.decl.0, b.decl.1, 1)) {
          Resolved::Node("VariableDeclarator", b.decl)
        } else {
          visited.push((b.decl.0, b.decl.1, 1));
          self.last_init.set(Some(init));
          self.resolve_expr(init, visited)
        }
      },
      BindKind::Var(None) => Resolved::NoNode,
      BindKind::Pattern(_) => Resolved::Node("VariableDeclarator", b.decl),
      BindKind::Other(ty) => Resolved::Node(ty, b.decl),
    };
    // `this.find(p => p.node === ret.node)`: the reference sits inside what it resolved to.
    let ret_span = match &ret {
      Resolved::Expr(e) => Some(sp(e.span())),
      Resolved::Node(_, s) => Some(*s),
      _ => None,
    };
    if let Some(s) = ret_span
      && s.0 <= at.0
      && at.1 <= s.1
    {
      return None;
    }
    Some(ret)
  }

  /// Babel's `resolve()` on an expression: `_resolve(path) || path`.
  fn resolve_expr(
    &self,
    e: &'p Expression<'a>,
    visited: &mut Vec<(u32, u32, u8)>,
  ) -> Resolved<'p, 'a> {
    let inner = e.without_parentheses();
    if let Expression::Identifier(id) = inner {
      if self.local(id.name.as_str(), id.span.start).is_some() {
        return Resolved::Expr(inner);
      }
      let at = sp(id.span);
      if visited.contains(&(at.0, at.1, 2)) {
        return Resolved::Expr(inner);
      }
      visited.push((at.0, at.1, 2));
      if let Some(r) = self.resolve_ident(id.name.as_str(), at, visited) {
        return r;
      }
    }
    Resolved::Expr(inner)
  }

  /// A named import under `experimental_crossFileParsing`: the other file's `export const`.
  fn import_file(
    &mut self,
    local: &str,
    path: &PathBuf,
    export: &str,
    decl: (u32, u32),
  ) -> Res<Option<Val>> {
    let Some(_in_progress) = files::InProgress::enter(path) else {
      return self.fail(IMPORT_FILE_EVAL_ERROR, Some(decl));
    };
    let r = file_exports(path, self.opts);
    let exports = match r {
      Ok(e) => e,
      Err(msg) => return Err(builtins::thrown(msg)),
    };
    if !CROSS_FILE_EVALUATES {
      return self.fail(IMPORT_FILE_PARSING_ERROR, Some(decl));
    }
    let v = match exports.get(export) {
      None => Val::Undefined,
      Some(FileExport::Value(v)) => v.clone(),
      Some(FileExport::Deopt(reason)) => return self.fail(reason.clone(), Some(decl)),
      Some(FileExport::Error(msg)) => return Err(builtins::thrown(msg.clone())),
    };
    if let Some(src) = self.scope.imports.var_sources.get(local) {
      self.scope.used_imports.borrow_mut().insert(*src);
    }
    Ok(Some(v))
  }

  /// The value a top-level computed name holds, by reference (no clone of large objects).
  pub(super) fn value_ref(&self, e: &Expression<'a>) -> Option<&'s Val> {
    let Expression::Identifier(o) = e.without_parentheses() else {
      return None;
    };
    let name = o.name.as_str();
    let b = self.scope.bindings.lookup(name, o.span.start)?;
    if b.scope != (0, u32::MAX) || b.violated || b.mutated {
      return None;
    }
    self.scope.values.get(name)
  }
}
