//! Declaration relationships for TypeScript namespaces and enums, built from
//! the oxc AST with the binder's contexts.
//!
//! A port of `swc_ecma_utils` 36.1.0 `ts_bindings` (Apache-2.0), the parts
//! SWC's resolver uses for its TypeScript namespace pass: declarations keyed
//! by `(name, Ctxt)`, namespace bodies, containers and their members, and
//! `import x = ...` aliases. The SWC version walks SWC's AST; `collect` walks
//! oxc's, visiting the nodes the lowering turns into the IR nodes SWC's
//! collector visits.

use rustc_hash::FxHashMap;

use crate::ctxt::Ctxt;

mod aliases;
mod collect;
mod exports;
mod lookup;
mod scopes;

pub(crate) use collect::collect;
use scopes::ScopeOwners;
pub(crate) use scopes::{TsLexicalNamespaceId, TsLexicalScopes};

/// A binding identity: name and context.
pub(crate) type Id = (String, Ctxt);

macro_rules! arena_id {
  ($name:ident) => {
    #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
    pub(crate) struct $name(u32);

    impl $name {
      pub(super) fn from_index(index: usize) -> Self {
        Self(u32::try_from(index).expect("binding arena index fits in u32"))
      }

      #[allow(dead_code)]
      pub(super) fn index(self) -> usize {
        self.0 as usize
      }
    }
  };
}

arena_id!(TsContainerId);
arena_id!(TsMemberId);
arena_id!(TsNamespaceBodyId);
arena_id!(TsDeclarationId);
arena_id!(TsAliasId);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TsValueTarget {
  Binding(TsDeclarationId),
  EnumMember(TsMemberId),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TsReferenceSpace {
  Value,
  Type,
  Namespace,
  TypeQuery,
  Any,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MemberKind {
  Namespace,
  Enum,
}

#[derive(Debug)]
#[allow(dead_code)]
pub(crate) struct TsMember {
  pub(crate) owner: TsContainerId,
  pub(crate) name: String,
  pub(crate) value: Option<TsDeclarationId>,
  pub(crate) erased: Option<TsDeclarationId>,
  pub(crate) container: Option<TsContainerId>,
  kind: MemberKind,
}

impl TsMember {
  pub(crate) fn is_enum_member(&self) -> bool {
    self.kind == MemberKind::Enum
  }
}

#[derive(Debug)]
struct Container {
  #[allow(dead_code)]
  declaration: TsDeclarationId,
}

#[derive(Debug)]
struct DeclFacts {
  id: Id,
  owner: Option<TsNamespaceBodyId>,
  member: Option<TsMemberId>,
  container: Option<TsContainerId>,
  export_target: Option<TsDeclarationId>,
  alias: Option<TsAliasId>,
  value_space: bool,
  type_space: bool,
  ambient: bool,
}

#[derive(Debug)]
struct AliasPath {
  root: Id,
  members: Vec<String>,
}

#[derive(Debug)]
pub(crate) struct TsAlias {
  pub(crate) declaration: TsDeclarationId,
  pub(crate) is_type_only: bool,
  path: Option<AliasPath>,
}

#[derive(Debug, Clone, Copy)]
enum AliasState {
  Pending,
  Resolving,
  Resolved(TsValueTarget),
  Unknown,
}

#[derive(Debug)]
struct NamespaceBody {
  container: TsContainerId,
  parent: Option<TsNamespaceBodyId>,
}

struct NamespaceExport {
  body: TsNamespaceBodyId,
  source: Id,
  name: String,
  type_only: bool,
}

#[derive(Debug, Default)]
pub(crate) struct TsBindings {
  containers: Vec<Container>,
  members: Vec<TsMember>,
  members_by_name: FxHashMap<(TsContainerId, String), TsMemberId>,
  declarations: Vec<DeclFacts>,
  declarations_by_id: FxHashMap<Id, TsDeclarationId>,
  aliases: Vec<TsAlias>,
  alias_states: Vec<AliasState>,
  bodies: Vec<NamespaceBody>,
  /// Each body by the start of its node (`TSNamespaceDeclarationBody`), so
  /// the completion walk finds a body by identity whatever its own order.
  bodies_by_start: FxHashMap<u32, TsNamespaceBodyId>,
  erased_scopes: ScopeOwners,
}

impl TsBindings {
  pub(crate) fn with_lexical_scopes(mut self, scopes: TsLexicalScopes) -> Self {
    self.erased_scopes = scopes.resolve(&self);
    self
  }

  /// The body whose node starts at `start`.
  pub(crate) fn namespace_body(&self, start: u32) -> Option<TsNamespaceBodyId> {
    self.bodies_by_start.get(&start).copied()
  }

  pub(crate) fn container(&self, declaration: &Id) -> Option<TsContainerId> {
    self
      .declaration_id(declaration)
      .and_then(|declaration| self.declaration_container(declaration))
  }

  pub(crate) fn declaration(&self, declaration: TsDeclarationId) -> &Id {
    &self.declarations[declaration.index()].id
  }

  pub(crate) fn declaration_id(&self, id: &Id) -> Option<TsDeclarationId> {
    self.declarations_by_id.get(id).copied()
  }

  fn lookup_declaration(&self, name: &str, ctxt: Ctxt) -> Option<TsDeclarationId> {
    // The key owns its name; look up without allocating when possible.
    self
      .declarations_by_id
      .get(&(name.to_owned(), ctxt))
      .copied()
  }

  pub(crate) fn declaration_container(
    &self,
    declaration: TsDeclarationId,
  ) -> Option<TsContainerId> {
    let declaration = &self.declarations[declaration.index()];
    declaration.container.or_else(|| {
      declaration
        .member
        .and_then(|member| self.member(member).container)
    })
  }

  pub(crate) fn member(&self, member: TsMemberId) -> &TsMember {
    &self.members[member.index()]
  }

  pub(crate) fn named_member(&self, container: TsContainerId, name: &str) -> Option<TsMemberId> {
    self
      .members_by_name
      .get(&(container, name.to_owned()))
      .copied()
  }

  pub(crate) fn aliases(&self) -> impl Iterator<Item = TsAliasId> + '_ {
    (0..self.aliases.len()).map(TsAliasId::from_index)
  }

  pub(crate) fn alias(&self, alias: TsAliasId) -> &TsAlias {
    &self.aliases[alias.index()]
  }

  fn declaration_alias(&self, declaration: TsDeclarationId) -> Option<TsAliasId> {
    self.declarations[declaration.index()].alias
  }

  fn alias_target(&self, alias: TsAliasId) -> Option<TsValueTarget> {
    match self.alias_states[alias.index()] {
      AliasState::Resolved(target) => Some(target),
      AliasState::Pending | AliasState::Resolving | AliasState::Unknown => None,
    }
  }

  pub(crate) fn alias_has_value(&self, alias: TsAliasId) -> bool {
    if self.alias(alias).is_type_only {
      return false;
    }
    match self.alias_target(alias) {
      Some(TsValueTarget::Binding(declaration)) => {
        self.declarations[declaration.index()].value_space
      },
      Some(TsValueTarget::EnumMember(_)) | None => true,
    }
  }

  fn target_has_space(&self, target: TsValueTarget, space: TsReferenceSpace) -> bool {
    let TsValueTarget::Binding(declaration) = target else {
      return matches!(
        space,
        TsReferenceSpace::Value | TsReferenceSpace::TypeQuery | TsReferenceSpace::Any
      );
    };
    let facts = &self.declarations[declaration.index()];
    match space {
      TsReferenceSpace::Value | TsReferenceSpace::TypeQuery => facts.value_space,
      TsReferenceSpace::Type => {
        facts.type_space
          || facts.member.is_some_and(|member| {
            self
              .member(member)
              .erased
              .is_some_and(|ty| self.declarations[ty.index()].type_space)
          })
      },
      TsReferenceSpace::Namespace => self.declaration_container(declaration).is_some(),
      TsReferenceSpace::Any => true,
    }
  }

  fn declaration_has_space(&self, declaration: TsDeclarationId, space: TsReferenceSpace) -> bool {
    let facts = &self.declarations[declaration.index()];
    let source = facts.export_target.unwrap_or(declaration);
    if let Some(alias) = self.declaration_alias(source) {
      if space == TsReferenceSpace::Value {
        return self.alias_has_value(alias);
      }
      return self
        .alias_target(alias)
        .is_none_or(|target| self.target_has_space(target, space));
    }
    self.target_has_space(TsValueTarget::Binding(source), space)
  }

  fn canonical_value_declaration(&self, declaration: TsDeclarationId) -> TsDeclarationId {
    let facts = &self.declarations[declaration.index()];
    facts
      .export_target
      .or_else(|| facts.member.and_then(|member| self.member(member).value))
      .unwrap_or(declaration)
  }

  fn register(&mut self, id: Id, owner: Option<TsNamespaceBodyId>) -> TsDeclarationId {
    if let Some(&declaration) = self.declarations_by_id.get(&id) {
      self.declarations[declaration.index()].owner = owner;
      return declaration;
    }
    let declaration = TsDeclarationId::from_index(self.declarations.len());
    self.declarations.push(DeclFacts {
      id: id.clone(),
      owner,
      member: None,
      container: None,
      export_target: None,
      alias: None,
      value_space: false,
      type_space: false,
      ambient: false,
    });
    self.declarations_by_id.insert(id, declaration);
    declaration
  }

  /// `ident_namespace_reference`: the declaration a reference `(name, ctxt)`
  /// resolves to through the enclosing namespace bodies (innermost last).
  pub(crate) fn namespace_reference(
    &self,
    name: &str,
    ctxt: Ctxt,
    bodies: &[TsNamespaceBodyId],
    space: TsReferenceSpace,
  ) -> Option<&Id> {
    lookup::NamespaceCandidates::new(self, name, ctxt, bodies.iter().rev().copied(), space)
      .find(|&declaration| self.declaration_has_space(declaration, space))
      .map(|declaration| self.declaration(declaration))
  }

  fn add_member(&mut self, owner: TsContainerId, name: String) -> TsMemberId {
    if let Some(&member) = self.members_by_name.get(&(owner, name.clone())) {
      return member;
    }
    let member = TsMemberId::from_index(self.members.len());
    self.members.push(TsMember {
      owner,
      name: name.clone(),
      value: None,
      erased: None,
      container: None,
      kind: MemberKind::Namespace,
    });
    self.members_by_name.insert((owner, name), member);
    member
  }
}
