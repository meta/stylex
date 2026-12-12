//! File-system facts for caches that outlive one transform. Every check a cached computation
//! makes on the file system goes through `probe`, which records it. A cache entry keeps the
//! list, and a later hit is used only while each recorded path still looks the same: one
//! `stat` per path, no reads.
//!
//! A file changed again within the file system's timestamp granularity can keep its stamp, so a
//! content stamp taken less than `RACY` after the file's last change is never trusted (git's
//! "racy clean" rule). The computation then runs again until the file has aged.
//!
//! Inside one transform (`scope`) each path is stat'ed at most once.

use std::cell::RefCell;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

/// What a cached computation relied on about a path.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Mode {
  /// Whether it exists and what it is (file, directory), and which file it is.
  Exists,
  /// Also its contents (size and change times).
  Content,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
  Missing,
  File,
  Dir,
  Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
  pub kind: Kind,
  id: (u64, u64),
  len: u64,
  mtime: Option<SystemTime>,
  ctime: (i64, i64),
}

/// Content stamps younger than this are not trusted.
const RACY: Duration = Duration::from_secs(3);

impl Stamp {
  const MISSING: Stamp = Stamp {
    kind: Kind::Missing,
    id: (0, 0),
    len: 0,
    mtime: None,
    ctime: (0, 0),
  };

  fn of(meta: &std::fs::Metadata, mode: Mode) -> Stamp {
    let kind = if meta.is_file() {
      Kind::File
    } else if meta.is_dir() {
      Kind::Dir
    } else {
      Kind::Other
    };
    #[cfg(unix)]
    let (id, ctime) = {
      use std::os::unix::fs::MetadataExt;
      ((meta.dev(), meta.ino()), (meta.ctime(), meta.ctime_nsec()))
    };
    #[cfg(not(unix))]
    let (id, ctime) = ((0, 0), (0, 0));
    match mode {
      Mode::Exists => Stamp {
        kind,
        id,
        len: 0,
        mtime: None,
        ctime: (0, 0),
      },
      Mode::Content => Stamp {
        kind,
        id,
        len: meta.len(),
        mtime: meta.modified().ok(),
        ctime,
      },
    }
  }

  /// The stamps for `Exists` and `Content`, from one `stat`.
  fn read(path: &Path) -> [Stamp; 2] {
    match std::fs::metadata(path) {
      Ok(m) => [Stamp::of(&m, Mode::Exists), Stamp::of(&m, Mode::Content)],
      Err(_) => [Stamp::MISSING; 2],
    }
  }

  /// True when the file changed so recently that a later change could keep this stamp.
  pub fn is_racy(&self) -> bool {
    self.racy(SystemTime::now())
  }

  /// True when the file changed so recently that a later change could keep this stamp.
  fn racy(&self, now: SystemTime) -> bool {
    if self.kind == Kind::Missing {
      return false;
    }
    let recent = |t: SystemTime| t + RACY > now;
    self.mtime.is_some_and(recent) || self.ctime().is_some_and(recent)
  }

  /// The inode change time, where the platform has one.
  #[cfg(unix)]
  fn ctime(&self) -> Option<SystemTime> {
    if self.ctime == (0, 0) {
      return None;
    }
    let secs = self.ctime.0;
    Some(if secs >= 0 {
      SystemTime::UNIX_EPOCH + Duration::new(secs as u64, self.ctime.1 as u32)
    } else {
      SystemTime::UNIX_EPOCH
    })
  }

  #[cfg(not(unix))]
  fn ctime(&self) -> Option<SystemTime> {
    None
  }
}

#[derive(Clone, Debug)]
pub struct Dep {
  path: PathBuf,
  mode: Mode,
  stamp: Stamp,
  /// Never valid: see `RACY`.
  racy: bool,
}

/// The file-system facts a computation relied on.
pub type Deps = Arc<[Dep]>;

thread_local! {
  static FRAMES: RefCell<Vec<Vec<Dep>>> = const { RefCell::new(Vec::new()) };
  /// Stamps seen in the current transform, by path, for `Exists` and `Content`. Keyed by the
  /// path's bytes, which hash much faster than `Path`'s components.
  static MEMO: RefCell<Option<crate::fx::HashMap<OsString, [Stamp; 2]>>> =
    const { RefCell::new(None) };
}

/// Runs one transform. The file system counts as unchanged while it runs.
pub fn scope<T>(f: impl FnOnce() -> T) -> T {
  struct Reset;
  impl Drop for Reset {
    fn drop(&mut self) {
      MEMO.with(|m| *m.borrow_mut() = None);
    }
  }
  if MEMO.with(|m| m.borrow().is_some()) {
    return f();
  }
  MEMO.with(|m| *m.borrow_mut() = Some(Default::default()));
  let _reset = Reset;
  f()
}

fn stat(path: &Path, mode: Mode) -> Stamp {
  let i = mode as usize;
  if let Some(s) = MEMO.with(|m| {
    m.borrow()
      .as_ref()
      .and_then(|m| m.get(path.as_os_str()).map(|e| e[i]))
  }) {
    return s;
  }
  let s = Stamp::read(path);
  MEMO.with(|m| {
    if let Some(m) = m.borrow_mut().as_mut() {
      m.insert(path.as_os_str().to_owned(), s);
    }
  });
  s[i]
}

fn note(deps: &[Dep]) {
  FRAMES.with(|f| {
    if let Some(top) = f.borrow_mut().last_mut() {
      top.extend_from_slice(deps);
    }
  });
}

/// Stats `path` and records the fact for the computations running on this thread.
pub fn probe(path: &Path, mode: Mode) -> Stamp {
  let stamp = stat(path, mode);
  FRAMES.with(|f| {
    if let Some(top) = f.borrow_mut().last_mut() {
      let racy = mode == Mode::Content && stamp.racy(SystemTime::now());
      top.push(Dep {
        path: path.to_path_buf(),
        mode,
        stamp,
        racy,
      });
    }
  });
  stamp
}

/// Runs `f` and returns what it relied on. Nested runs also count for the outer ones.
pub fn record<T>(f: impl FnOnce() -> T) -> (T, Deps) {
  struct Pop;
  impl Drop for Pop {
    fn drop(&mut self) {
      FRAMES.with(|f| {
        f.borrow_mut().pop();
      });
    }
  }
  FRAMES.with(|fr| fr.borrow_mut().push(Vec::new()));
  let pop = Pop;
  let out = f();
  let mut deps = FRAMES.with(|fr| std::mem::take(fr.borrow_mut().last_mut().unwrap()));
  drop(pop);
  deps.sort_by(|a, b| (&a.path, a.mode).cmp(&(&b.path, b.mode)));
  deps.dedup_by(|a, b| a.path == b.path && a.mode == b.mode);
  note(&deps);
  (out, deps.into())
}

/// True while every fact in `deps` still holds. Then they count for the computations running.
pub fn still_valid(deps: &Deps) -> bool {
  let ok = deps
    .iter()
    .all(|d| !d.racy && stat(&d.path, d.mode) == d.stamp);
  if ok {
    note(deps);
  }
  ok
}

/// A map whose entries hold only while the file-system facts they were computed from hold.
/// Bounded: past `cap` entries it starts over.
pub struct FreshMap<K, V> {
  map: crate::fx::HashMap<K, (Deps, V)>,
  cap: usize,
}

impl<K: std::hash::Hash + Eq, V: Clone> FreshMap<K, V> {
  pub fn new(cap: usize) -> Self {
    FreshMap {
      map: Default::default(),
      cap,
    }
  }

  pub fn get(&self, k: &K) -> Option<(Deps, V)> {
    self.map.get(k).map(|(d, v)| (d.clone(), v.clone()))
  }

  pub fn insert(&mut self, k: K, deps: Deps, v: V) {
    if self.map.len() >= self.cap {
      self.map.clear();
    }
    self.map.insert(k, (deps, v));
  }

  #[cfg(test)]
  fn len(&self) -> usize {
    self.map.len()
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn fresh_map_is_bounded() {
    let mut m: FreshMap<u32, u32> = FreshMap::new(4);
    for i in 0..10 {
      m.insert(i, Arc::from(Vec::new()), i);
    }
    assert!(m.len() <= 4);
  }
}
