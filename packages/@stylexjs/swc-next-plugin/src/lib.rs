//! SWC owns the input AST. Only the adapter knows about SWC syntax contexts,
//! comments and byte positions. All StyleX passes run in the shared compiler.
#![cfg(target_arch = "wasm32")]

mod positions;

use serde_json::Value;
use stylex_compiler::{host, options::Opts};
use swc_core::{
  common::{FileName, Mark, SourceMap, Spanned, SyntaxContext, sync::Lrc},
  ecma::{
    ast::*,
    codegen::{Emitter, text_writer::JsWriter},
    parser::{EsSyntax, Syntax, TsSyntax, parse_file_as_program},
    transforms::base::resolver,
    visit::{Visit, VisitMutWith, VisitWith},
  },
  plugin::{
    errors::HANDLER,
    metadata::{TransformPluginMetadataContextKind as Context, TransformPluginProgramMetadata},
    plugin_transform,
  },
};

// Most modules in a Next application need no transformation. In particular, leave
// their syntax contexts, comments and source positions completely untouched.
struct Candidate<'a> {
  opts: &'a Opts,
  found: bool,
  top_level: Option<Mark>,
}

impl Visit for Candidate<'_> {
  fn visit_import_decl(&mut self, import: &ImportDecl) {
    if let Some(first) = import.specifiers.first() {
      let ctxt = first.local().ctxt;
      if ctxt != SyntaxContext::empty() {
        self.top_level = Some(ctxt.outer());
      }
    }
    self.visit_str(&import.src);
  }

  fn visit_str(&mut self, s: &Str) {
    if !self.found
      && let Some(value) = s.value.as_str()
    {
      self.found = !stylex_compiler::parse::cannot_use_stylex(value, self.opts);
    }
  }

  fn visit_jsx_attr(&mut self, attr: &JSXAttr) {
    if let JSXAttrName::Ident(id) = &attr.name
      && Some(id.sym.as_ref()) == self.opts.sx_prop_name.as_deref()
    {
      self.found = true;
    }
    attr.visit_children_with(self);
  }
}

fn compile(
  program: &Program,
  meta: &TransformPluginProgramMetadata,
) -> Result<Option<Program>, String> {
  let mut config: Value = serde_json::from_str(
    &meta
      .get_transform_plugin_config()
      .unwrap_or_else(|| "{}".into()),
  )
  .map_err(|e| format!("Invalid StyleX configuration: {e}"))?;
  let obj = config
    .as_object_mut()
    .ok_or("StyleX options must be an object")?;
  // SWC has no Babel metadata channel. Inject by default, or let PostCSS extract the rules.
  obj.entry("runtimeInjection").or_insert(Value::Bool(true));
  let mut opts = Opts::from_json(&config);
  if let Some(filename) = meta.get_context(&Context::Filename) {
    opts.filename = Some(filename);
  }
  opts.script = program.is_script();
  opts.host_parsed = true;
  opts.edits = true;
  let mut candidate = Candidate {
    opts: &opts,
    found: false,
    top_level: None,
  };
  program.visit_with(&mut candidate);
  if !candidate.found {
    return Ok(None);
  }

  // Emit the current SWC program, not the original file. Earlier passes may
  // have erased types or rewritten imports. Comments stay in the host map.
  let cm: Lrc<SourceMap> = Default::default();
  let mut bytes = Vec::new();
  let mut mappings = Vec::new();
  Emitter {
    cfg: Default::default(),
    cm: cm.clone(),
    comments: None,
    wr: JsWriter::new(cm.clone(), "\n", &mut bytes, Some(&mut mappings)),
  }
  .emit_program(program)
  .map_err(|e| e.to_string())?;
  let code = String::from_utf8(bytes).map_err(|e| e.to_string())?;
  let done = match host::run(&code, &opts) {
    Ok(done) => done,
    Err(e) if e == host::NEEDS_HOST => {
      return Err(
        "This expression requires a JavaScript callback. Use the OXC adapter to evaluate it."
          .into(),
      );
    },
    Err(e) => {
      let Some((message, location)) = e.split_once('\0') else {
        return Err(e);
      };
      let span = positions::diagnostic(location, &mappings, program.span());
      HANDLER.with(|h| {
        h.struct_span_err(span, &format!("StyleX: {message}"))
          .emit()
      });
      return Ok(None);
    },
  };
  for warning in done.warnings {
    HANDLER.with(|h| h.struct_warn(&warning).emit());
  }
  if done.out.code == code {
    return Ok(None);
  }
  let name = opts.filename.as_deref().unwrap_or_default();
  let syntax = if name.ends_with(".tsx")
    || name.ends_with(".ts")
    || name.ends_with(".mts")
    || name.ends_with(".cts")
  {
    Syntax::Typescript(TsSyntax {
      tsx: name.ends_with(".tsx"),
      decorators: true,
      ..Default::default()
    })
  } else {
    Syntax::Es(EsSyntax {
      jsx: true,
      decorators: true,
      decorators_before_export: true,
      ..Default::default()
    })
  };
  let file = cm.new_source_file(FileName::Custom(name.to_owned()).into(), done.out.code);
  let mut errors = Vec::new();
  let mut result = parse_file_as_program(&file, syntax, EsVersion::latest(), None, &mut errors)
    .map_err(|e| format!("StyleX output could not be parsed: {}", e.kind().msg()))?;
  if let Some(e) = errors.first() {
    return Err(format!("Invalid StyleX output: {}", e.kind().msg()));
  }
  let top_level = candidate.top_level.unwrap_or_default();
  result.visit_mut_with(&mut resolver(
    meta.unresolved_mark,
    top_level,
    syntax.typescript(),
  ));
  result.visit_mut_with(&mut positions::Positions::new(
    &code,
    mappings,
    done.out.edits.as_deref().unwrap_or_default(),
    file.start_pos,
    program.span(),
  ));
  Ok(Some(result))
}

#[plugin_transform]
pub fn process_transform(program: Program, metadata: TransformPluginProgramMetadata) -> Program {
  match compile(&program, &metadata) {
    Ok(Some(output)) => output,
    Ok(None) => program,
    Err(message) => {
      HANDLER.with(|h| {
        h.struct_span_err(program.span(), &format!("StyleX: {message}"))
          .emit()
      });
      program
    },
  }
}
