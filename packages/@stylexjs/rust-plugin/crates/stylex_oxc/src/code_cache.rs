//! Storage for V8's code cache of the package's own JS (js/index.js).
//!
//! Compiling the package's JS is most of a fresh process's first call, so js/index.js compiles
//! it with `vm.Script` and keeps V8's cached data between processes. This module only reads and
//! writes the bytes. A cache file is named by a hash of the key (Node and V8 version, flags and
//! the JS sources) and holds the same hash, a hash of its payload and the blob lengths. Anything
//! that does not check out reads as no cache.
//!
//! The directory is the caller's (one per user under the temp dir). On Unix it must be a real
//! directory owned by `uid` with no group or other access, and cache files must be regular files
//! owned by `uid`. Writes go to a temporary file renamed into place, so readers never see a
//! partial file.

use std::fs;
use std::hash::Hasher;
use std::io::Write;
use std::path::{Path, PathBuf};

const MAGIC: &[u8; 8] = b"SXCODE02";
/// Cache files kept per directory, about 46 KB each: one per package copy, Node build and
/// flags in use. Test runs that start Node with many flag sets fill a small cap and evict the
/// caches in daily use.
const KEEP: usize = 64;

fn hash(parts: &[&[u8]]) -> u64 {
  // xxh3: stable for a given addon build, which is all a cache needs, and several times faster
  // than SipHash over the 45 KB key and the 45 KB payload a first call reads.
  let mut h = stylex_css::utils::hash::WideHasher::new();
  for p in parts {
    h.write_usize(p.len());
    h.write(p);
  }
  h.finish()
}

#[cfg(unix)]
fn owned_private(meta: &fs::Metadata, uid: Option<u32>) -> bool {
  use std::os::unix::fs::MetadataExt;
  uid.is_some_and(|u| meta.uid() == u) && meta.mode() & 0o077 == 0
}

#[cfg(not(unix))]
fn owned_private(_meta: &fs::Metadata, _uid: Option<u32>) -> bool {
  true
}

/// The directory, made if missing, when it is safe to use.
fn checked_dir(dir: &str, uid: Option<u32>) -> Option<&Path> {
  let path = Path::new(dir);
  let meta = match fs::symlink_metadata(path) {
    Ok(m) => m,
    Err(_) => {
      #[cfg(unix)]
      let b = {
        let mut b = fs::DirBuilder::new();
        std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
        b
      };
      #[cfg(not(unix))]
      let b = fs::DirBuilder::new();
      b.create(path).ok()?;
      fs::symlink_metadata(path).ok()?
    },
  };
  (meta.is_dir() && owned_private(&meta, uid)).then_some(path)
}

fn file_of(dir: &Path, key: u64) -> PathBuf {
  dir.join(format!("{key:016x}.bin"))
}

/// The cached blobs for `key`, or `None`.
pub fn read(dir: &str, uid: Option<u32>, key: &str) -> Option<Vec<Vec<u8>>> {
  let dir = checked_dir(dir, uid)?;
  let k = hash(&[key.as_bytes()]);
  let path = file_of(dir, k);
  let meta = fs::symlink_metadata(&path).ok()?;
  if !meta.is_file() || !owned_private(&meta, uid) {
    return None;
  }
  let bytes = fs::read(&path).ok()?;
  parse(&bytes, k)
}

fn parse(bytes: &[u8], key: u64) -> Option<Vec<Vec<u8>>> {
  let u64_at = |i: usize| Some(u64::from_le_bytes(bytes.get(i..i + 8)?.try_into().ok()?));
  let u32_at = |i: usize| Some(u32::from_le_bytes(bytes.get(i..i + 4)?.try_into().ok()?) as usize);
  if bytes.get(..8)? != MAGIC || u64_at(8)? != key {
    return None;
  }
  let sum = u64_at(16)?;
  let n = u32_at(24)?;
  let mut at = 28usize.checked_add(n.checked_mul(4)?)?;
  if hash(&[bytes.get(at..)?]) != sum {
    return None;
  }
  let mut out = Vec::with_capacity(n);
  for i in 0..n {
    let len = u32_at(28 + i * 4)?;
    out.push(bytes.get(at..at.checked_add(len)?)?.to_vec());
    at += len;
  }
  (at == bytes.len()).then_some(out)
}

/// Stores `blobs` for `key`. Errors are ignored: the cache is only a speedup.
pub fn write(dir: &str, uid: Option<u32>, key: &str, blobs: &[&[u8]]) {
  let Some(dir) = checked_dir(dir, uid) else {
    return;
  };
  let k = hash(&[key.as_bytes()]);
  let payload: Vec<u8> = blobs.concat();
  let mut bytes = Vec::with_capacity(28 + blobs.len() * 4 + payload.len());
  bytes.extend_from_slice(MAGIC);
  bytes.extend_from_slice(&k.to_le_bytes());
  bytes.extend_from_slice(&hash(&[&payload]).to_le_bytes());
  bytes.extend_from_slice(&(blobs.len() as u32).to_le_bytes());
  for b in blobs {
    bytes.extend_from_slice(&(b.len() as u32).to_le_bytes());
  }
  bytes.extend_from_slice(&payload);
  let nanos = std::time::SystemTime::now()
    .duration_since(std::time::UNIX_EPOCH)
    .map_or(0, |d| d.subsec_nanos());
  let tmp = dir.join(format!("{k:016x}.{}.{nanos}.tmp", std::process::id()));
  let mut opts = fs::OpenOptions::new();
  opts.write(true).create_new(true);
  #[cfg(unix)]
  std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
  let written = opts
    .open(&tmp)
    .and_then(|mut f| f.write_all(&bytes))
    .and_then(|()| fs::rename(&tmp, file_of(dir, k)));
  if written.is_err() {
    let _ = fs::remove_file(&tmp);
    return;
  }
  prune(dir);
}

/// Keeps the newest `KEEP` cache files and drops temporary files older than a day.
fn prune(dir: &Path) {
  let Ok(entries) = fs::read_dir(dir) else {
    return;
  };
  let now = std::time::SystemTime::now();
  let mut caches = Vec::new();
  for e in entries.flatten() {
    let path = e.path();
    let Some(ext) = path.extension().and_then(|x| x.to_str()) else {
      continue;
    };
    let Ok(modified) = e.metadata().and_then(|m| m.modified()) else {
      continue;
    };
    match ext {
      "bin" => caches.push((modified, path)),
      "tmp"
        if now
          .duration_since(modified)
          .is_ok_and(|d| d.as_secs() > 86_400) =>
      {
        let _ = fs::remove_file(&path);
      },
      _ => {},
    }
  }
  if caches.len() > KEEP {
    caches.sort();
    for (_, path) in &caches[..caches.len() - KEEP] {
      let _ = fs::remove_file(path);
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  /// A fresh directory for one test, and the uid this process writes files as.
  fn scratch(name: &str) -> (String, Option<u32>) {
    let d = std::env::temp_dir().join(format!("sx-code-cache-test-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    let uid = owner(&d);
    (d.to_string_lossy().into_owned(), uid)
  }

  #[cfg(unix)]
  fn owner(d: &Path) -> Option<u32> {
    use std::os::unix::fs::MetadataExt;
    if !d.exists() {
      let mut b = fs::DirBuilder::new();
      std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
      b.create(d).ok()?;
    }
    Some(fs::metadata(d).ok()?.uid())
  }

  #[cfg(not(unix))]
  fn owner(_d: &Path) -> Option<u32> {
    None
  }

  #[test]
  fn prune_drops_temporary_files_older_than_a_day() {
    let (dir, _) = scratch("stale-tmp");
    let dir = Path::new(&dir);
    fs::create_dir_all(dir).unwrap();
    let (stale, fresh) = (dir.join("a.tmp"), dir.join("b.tmp"));
    fs::write(&stale, b"").unwrap();
    fs::write(&fresh, b"").unwrap();
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(2 * 86_400);
    let file = fs::File::options().write(true).open(&stale).unwrap();
    file.set_modified(old).unwrap();
    drop(file);
    prune(dir);
    assert!(!stale.exists());
    assert!(fresh.exists());
    let _ = fs::remove_dir_all(dir);
  }

  #[cfg(unix)]
  #[test]
  fn refuses_shared_or_foreign_dirs() {
    use std::os::unix::fs::PermissionsExt;
    let (dir, u) = scratch("perm");
    write(&dir, u, "k", &[b"x"]);
    assert!(read(&dir, u, "k").is_some());
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(read(&dir, u, "k"), None);
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(read(&dir, u.map(|u| u.wrapping_add(1)), "k"), None);
    assert_eq!(read(&dir, None, "k"), None);
    // A cache file others can write is refused too.
    let path = file_of(Path::new(&dir), hash(&[b"k"]));
    fs::set_permissions(&path, fs::Permissions::from_mode(0o666)).unwrap();
    assert_eq!(read(&dir, u, "k"), None);
    let _ = fs::remove_dir_all(&dir);
  }

  #[test]
  fn keeps_the_newest_files() {
    let (dir, u) = scratch("prune");
    for i in 0..(KEEP + 3) {
      write(&dir, u, &format!("k{i}"), &[b"x"]);
    }
    let n = fs::read_dir(&dir).unwrap().count();
    assert_eq!(n, KEEP);
    let _ = fs::remove_dir_all(&dir);
  }
}
