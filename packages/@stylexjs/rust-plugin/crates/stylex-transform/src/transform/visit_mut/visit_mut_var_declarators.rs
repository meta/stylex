use stylex_oxc_ast::{
  IdentLike,
  allocator::Vec as ArenaVec,
  ast::{BindingPattern, VariableDeclarator as VarDeclarator},
  visit::walk_mut,
};

use crate::StyleXTransform;
use stylex_enums::core::TransformationCycle;

impl<'a> StyleXTransform<'a> {
  pub(crate) fn visit_mut_var_declarators_impl(
    &mut self,
    var_declarators: &mut ArenaVec<'a, VarDeclarator<'a>>,
  ) {
    if self.state.cycle == TransformationCycle::Finalize {
      var_declarators.retain(|decl| {
        if let BindingPattern::BindingIdentifier(bind_ident) = &decl.id {
          let decl_id = bind_ident.to_id();

          // Matches Babel: only remembered StyleX namespace bindings are deleted (matched by Id).
          if self.state.is_style_var_ident(&**bind_ident)
            && self.state.decl_uses.contains_key(&decl_id)
          {
            return self.state.live_set.contains(&decl_id);
          }
        }

        true
      });
    }

    walk_mut::walk_variable_declarators(self, var_declarators);
  }
}

#[cfg(test)]
#[path = "tests/current_babel_cleanup.rs"]
mod current_babel_cleanup;
