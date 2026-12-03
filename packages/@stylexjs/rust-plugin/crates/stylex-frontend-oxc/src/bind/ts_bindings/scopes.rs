//! Lexical ownership from the binder's scope walk or from declaration
//! collection (`ts_bindings/scopes.rs`).

use indexmap::IndexSet;
use rustc_hash::{FxBuildHasher, FxHashMap};

use super::{Id, TsBindings, TsContainerId, TsNamespaceBodyId};
use crate::ctxt::Ctxt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TsLexicalNamespaceId(usize);

#[derive(Default, Debug)]
pub(crate) struct TsLexicalScopes {
  namespaces: IndexSet<Id, FxBuildHasher>,
  owners: FxHashMap<Ctxt, TsLexicalNamespaceId>,
}

impl TsLexicalScopes {
  /// Interns a namespace binding; the bool is whether it was new.
  pub(crate) fn namespace(&mut self, id: &Id) -> (TsLexicalNamespaceId, bool) {
    let (index, inserted) = self.namespaces.insert_full(id.clone());
    (TsLexicalNamespaceId(index), inserted)
  }

  pub(crate) fn scope(&mut self, ctxt: Ctxt, owner: TsLexicalNamespaceId) {
    self.owners.insert(ctxt, owner);
  }

  pub(crate) fn has_namespaces(&self) -> bool {
    !self.namespaces.is_empty()
  }

  pub(super) fn resolve(self, bindings: &TsBindings) -> ScopeOwners {
    if self.owners.is_empty() {
      return ScopeOwners::default();
    }
    let containers = self
      .namespaces
      .iter()
      .map(|id| bindings.container(id))
      .collect();
    ScopeOwners::Lexical {
      owners: self.owners,
      containers,
    }
  }
}

#[derive(Debug)]
pub(super) enum ScopeOwners {
  Bodies(FxHashMap<Ctxt, TsNamespaceBodyId>),
  Lexical {
    owners: FxHashMap<Ctxt, TsLexicalNamespaceId>,
    containers: Vec<Option<TsContainerId>>,
  },
}

impl Default for ScopeOwners {
  fn default() -> Self {
    Self::Bodies(FxHashMap::default())
  }
}

impl ScopeOwners {
  pub(super) fn insert(&mut self, ctxt: Ctxt, body: TsNamespaceBodyId) {
    let Self::Bodies(owners) = self else {
      unreachable!("lexical scope owners are attached after declaration collection");
    };
    owners.insert(ctxt, body);
  }

  pub(super) fn get(&self, ctxt: Ctxt) -> Option<ScopeOwner> {
    match self {
      Self::Bodies(owners) => owners.get(&ctxt).copied().map(ScopeOwner::Body),
      Self::Lexical { owners, containers } => owners
        .get(&ctxt)
        .and_then(|owner| containers[owner.0])
        .map(ScopeOwner::Container),
    }
  }
}

#[derive(Clone, Copy)]
pub(super) enum ScopeOwner {
  Body(TsNamespaceBodyId),
  Container(TsContainerId),
}

impl ScopeOwner {
  pub(super) fn matches(self, body: TsNamespaceBodyId, container: TsContainerId) -> bool {
    match self {
      Self::Body(owner) => owner == body,
      Self::Container(owner) => owner == container,
    }
  }
}
