//! Node's `path` module (`lib/path.js`) on strings: `path.posix` and `path.win32`, so file names
//! Babel computes with `path.relative`, `path.resolve` and `path.sep` come out the same here, on
//! every OS. `Win` picks the flavor; `HOST` is the one Node uses on this OS. Both flavors run in
//! tests on any OS. Owner: surface.

use std::path::{Path, PathBuf};

/// Which `path` Node uses: `path.win32` on Windows, `path.posix` elsewhere.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Win(pub bool);

pub(crate) const HOST: Win = Win(cfg!(windows));

impl Win {
  /// `path.sep`.
  pub(crate) fn sep(self) -> char {
    if self.0 { '\\' } else { '/' }
  }

  fn is_sep(self, c: char) -> bool {
    c == '/' || (self.0 && c == '\\')
  }
}

fn drive_letter(c: char) -> bool {
  c.is_ascii_alphabetic()
}

/// `normalizeString`: resolves `.` and `..` segments of a path without its root.
fn normalize_string(
  path: &[char],
  allow_above_root: bool,
  sep: char,
  is_sep: impl Fn(char) -> bool,
) -> String {
  let mut res: Vec<char> = vec![];
  let mut last_segment_length = 0usize;
  let mut last_slash: isize = -1;
  let mut dots: i32 = 0;
  let mut code = '\0';
  let n = path.len() as isize;
  let mut i: isize = 0;
  while i <= n {
    if i < n {
      code = path[i as usize];
    } else if is_sep(code) {
      break;
    } else {
      code = '/';
    }
    if is_sep(code) {
      if last_slash == i - 1 || dots == 1 {
        // nothing
      } else if dots == 2 {
        let ends_dotdot = res.len() >= 2
          && last_segment_length == 2
          && res[res.len() - 1] == '.'
          && res[res.len() - 2] == '.';
        if !ends_dotdot {
          if res.len() > 2 {
            match res.iter().rposition(|&c| c == sep) {
              None => {
                res.clear();
                last_segment_length = 0;
              },
              Some(k) => {
                res.truncate(k);
                // `res.length - 1 - res.lastIndexOf(sep)`, with lastIndexOf -1.
                last_segment_length = match res.iter().rposition(|&c| c == sep) {
                  Some(p) => res.len() - 1 - p,
                  None => res.len(),
                };
              },
            }
            last_slash = i;
            dots = 0;
            i += 1;
            continue;
          } else if !res.is_empty() {
            res.clear();
            last_segment_length = 0;
            last_slash = i;
            dots = 0;
            i += 1;
            continue;
          }
        }
        if allow_above_root {
          if !res.is_empty() {
            res.push(sep);
          }
          res.extend(['.', '.']);
          last_segment_length = 2;
        }
      } else {
        let seg = &path[(last_slash + 1) as usize..i as usize];
        if !res.is_empty() {
          res.push(sep);
        }
        res.extend_from_slice(seg);
        last_segment_length = (i - last_slash - 1) as usize;
      }
      last_slash = i;
      dots = 0;
    } else if code == '.' && dots != -1 {
      dots += 1;
    } else {
      dots = -1;
    }
    i += 1;
  }
  res.into_iter().collect()
}

/// The working directory as Node's `process.cwd()` gives it.
pub(crate) fn cwd() -> String {
  strip_verbatim(
    &std::env::current_dir()
      .unwrap_or_default()
      .to_string_lossy(),
  )
}

/// `path.resolve(...paths)` against `cwd`. On Windows, a path on another drive resolves against
/// that drive's working directory (`=D:` in the environment) or its root.
pub(crate) fn resolve(win: Win, cwd: &str, paths: &[&str]) -> String {
  if !win.0 {
    let mut resolved = String::new();
    let mut absolute = false;
    for p in paths.iter().rev().copied().chain(std::iter::once(cwd)) {
      if p.is_empty() {
        continue;
      }
      resolved = format!("{p}/{resolved}");
      absolute = p.starts_with('/');
      if absolute {
        break;
      }
    }
    let chars: Vec<char> = resolved.chars().collect();
    let tail = normalize_string(&chars, !absolute, '/', |c| c == '/');
    if absolute {
      return format!("/{tail}");
    }
    return if tail.is_empty() { ".".into() } else { tail };
  }
  let is_sep = |c: char| win.is_sep(c);
  let mut device = String::new();
  let mut tail = String::new();
  let mut absolute = false;
  let mut i = paths.len() as isize - 1;
  while i >= -1 {
    let path: String = if i >= 0 {
      let p = paths[i as usize];
      if p.is_empty() {
        i -= 1;
        continue;
      }
      p.to_string()
    } else if device.is_empty() {
      cwd.to_string()
    } else {
      let drive_cwd = drive_cwd(&device).unwrap_or_else(|| cwd.to_string());
      let dc: Vec<char> = drive_cwd.chars().collect();
      let same_drive =
        dc.len() >= 2 && dc[..2].iter().collect::<String>().to_lowercase() == device.to_lowercase();
      if !same_drive && dc.get(2) == Some(&'\\') {
        format!("{device}\\")
      } else {
        drive_cwd
      }
    };
    let p: Vec<char> = path.chars().collect();
    let len = p.len();
    let mut root_end = 0;
    let mut dev = String::new();
    let mut is_abs = false;
    let code = p[0];
    if len == 1 {
      if is_sep(code) {
        root_end = 1;
        is_abs = true;
      }
    } else if is_sep(code) {
      is_abs = true;
      if is_sep(p[1]) {
        if let Some((d, end)) = unc_root(&p, is_sep) {
          dev = d;
          root_end = end;
        }
      } else {
        root_end = 1;
      }
    } else if drive_letter(code) && p[1] == ':' {
      dev = p[..2].iter().collect();
      root_end = 2;
      if len > 2 && is_sep(p[2]) {
        is_abs = true;
        root_end = 3;
      }
    }
    if !dev.is_empty() {
      if !device.is_empty() {
        if dev.to_lowercase() != device.to_lowercase() {
          i -= 1;
          continue;
        }
      } else {
        device = dev;
      }
    }
    if absolute {
      if !device.is_empty() {
        break;
      }
    } else {
      tail = format!("{}\\{tail}", p[root_end..].iter().collect::<String>());
      absolute = is_abs;
      if is_abs && !device.is_empty() {
        break;
      }
    }
    i -= 1;
  }
  let chars: Vec<char> = tail.chars().collect();
  let tail = normalize_string(&chars, !absolute, '\\', is_sep);
  if absolute {
    format!("{device}\\{tail}")
  } else {
    let s = format!("{device}{tail}");
    if s.is_empty() { ".".into() } else { s }
  }
}

/// `\\server\share` at the start of `p` (which starts with two separators), and where it ends.
fn unc_root(p: &[char], is_sep: impl Fn(char) -> bool) -> Option<(String, usize)> {
  let len = p.len();
  let mut j = 2;
  let mut last = j;
  while j < len && !is_sep(p[j]) {
    j += 1;
  }
  if j < len && j != last {
    let first: String = p[last..j].iter().collect();
    last = j;
    while j < len && is_sep(p[j]) {
      j += 1;
    }
    if j < len && j != last {
      last = j;
      while j < len && !is_sep(p[j]) {
        j += 1;
      }
      if j == len || j != last {
        let share: String = p[last..j].iter().collect();
        return Some((format!("\\\\{first}\\{share}"), j));
      }
    }
  }
  None
}

#[cfg(windows)]
fn drive_cwd(device: &str) -> Option<String> {
  std::env::var(format!("={device}")).ok()
}

#[cfg(not(windows))]
fn drive_cwd(_device: &str) -> Option<String> {
  None
}

/// JS `toLowerCase` for the comparisons in `path.win32.relative`, one char for one char.
fn lower(c: char) -> char {
  let mut l = c.to_lowercase();
  match (l.next(), l.next()) {
    (Some(x), None) => x,
    _ => c,
  }
}

/// `path.relative(from, to)`.
pub(crate) fn relative(win: Win, cwd: &str, from: &str, to: &str) -> String {
  if from == to {
    return String::new();
  }
  let from_orig = resolve(win, cwd, &[from]);
  let to_orig = resolve(win, cwd, &[to]);
  if from_orig == to_orig {
    return String::new();
  }
  if !win.0 {
    let f: Vec<char> = from_orig.chars().collect();
    let t: Vec<char> = to_orig.chars().collect();
    let (from_start, to_start) = (1usize, 1usize);
    let from_end = f.len();
    let from_len = from_end - from_start;
    let to_len = t.len() - to_start;
    let length = from_len.min(to_len);
    let mut last_common_sep: isize = -1;
    let mut i = 0;
    while i < length {
      let c = f[from_start + i];
      if c != t[to_start + i] {
        break;
      } else if c == '/' {
        last_common_sep = i as isize;
      }
      i += 1;
    }
    if i == length {
      if to_len > length {
        if t[to_start + i] == '/' {
          return t[to_start + i + 1..].iter().collect();
        }
        if i == 0 {
          return t[to_start + i..].iter().collect();
        }
      } else if from_len > length {
        if f[from_start + i] == '/' {
          last_common_sep = i as isize;
        } else if i == 0 {
          last_common_sep = 0;
        }
      }
    }
    let mut out = String::new();
    let mut k = (from_start as isize + last_common_sep + 1) as usize;
    while k <= from_end {
      if k == from_end || f[k] == '/' {
        out.push_str(if out.is_empty() { ".." } else { "/.." });
      }
      k += 1;
    }
    let rest: String = t[(to_start as isize + last_common_sep) as usize..]
      .iter()
      .collect();
    return format!("{out}{rest}");
  }
  let from_chars: Vec<char> = from_orig.chars().collect();
  let to_chars: Vec<char> = to_orig.chars().collect();
  let f: Vec<char> = from_chars.iter().map(|&c| lower(c)).collect();
  let t: Vec<char> = to_chars.iter().map(|&c| lower(c)).collect();
  if f == t {
    return String::new();
  }
  let mut from_start = 0;
  while from_start < f.len() && f[from_start] == '\\' {
    from_start += 1;
  }
  let mut from_end = f.len();
  while from_end > from_start + 1 && f[from_end - 1] == '\\' {
    from_end -= 1;
  }
  let from_len = from_end - from_start;
  let mut to_start = 0;
  while to_start < t.len() && t[to_start] == '\\' {
    to_start += 1;
  }
  let mut to_end = t.len();
  while to_end > to_start + 1 && t[to_end - 1] == '\\' {
    to_end -= 1;
  }
  let to_len = to_end - to_start;
  let length = from_len.min(to_len);
  let mut last_common_sep: isize = -1;
  let mut i = 0;
  while i < length {
    let c = f[from_start + i];
    if c != t[to_start + i] {
      break;
    } else if c == '\\' {
      last_common_sep = i as isize;
    }
    i += 1;
  }
  if i != length {
    if last_common_sep == -1 {
      return to_orig;
    }
  } else {
    if to_len > length {
      if t[to_start + i] == '\\' {
        return to_chars[to_start + i + 1..to_end].iter().collect();
      }
      if i == 2 {
        return to_chars[to_start + i..to_end].iter().collect();
      }
    }
    if from_len > length {
      if f[from_start + i] == '\\' {
        last_common_sep = i as isize;
      } else if i == 2 {
        last_common_sep = 3;
      }
    }
    if last_common_sep == -1 {
      last_common_sep = 0;
    }
  }
  let mut out = String::new();
  let mut k = (from_start as isize + last_common_sep + 1) as usize;
  while k <= from_end {
    if k == from_end || f[k] == '\\' {
      out.push_str(if out.is_empty() { ".." } else { "\\.." });
    }
    k += 1;
  }
  let mut to_start = (to_start as isize + last_common_sep) as usize;
  if !out.is_empty() {
    let rest: String = to_chars[to_start..to_end].iter().collect();
    return format!("{out}{rest}");
  }
  if to_chars.get(to_start) == Some(&'\\') {
    to_start += 1;
  }
  to_chars[to_start..to_end].iter().collect()
}

/// `path.dirname(path)`.
pub(crate) fn dirname(win: Win, path: &str) -> String {
  let p: Vec<char> = path.chars().collect();
  let len = p.len();
  if len == 0 {
    return ".".into();
  }
  let is_sep = |c: char| win.is_sep(c);
  if !win.0 {
    let has_root = p[0] == '/';
    let mut end: isize = -1;
    let mut matched_slash = true;
    for i in (1..len).rev() {
      if p[i] == '/' {
        if !matched_slash {
          end = i as isize;
          break;
        }
      } else {
        matched_slash = false;
      }
    }
    if end == -1 {
      return if has_root { "/".into() } else { ".".into() };
    }
    if has_root && end == 1 {
      return "//".into();
    }
    return p[..end as usize].iter().collect();
  }
  if len == 1 {
    return if is_sep(p[0]) {
      path.into()
    } else {
      ".".into()
    };
  }
  let mut root_end: isize = -1;
  let mut offset = 0;
  if is_sep(p[0]) {
    root_end = 1;
    offset = 1;
    if is_sep(p[1]) {
      let mut j = 2;
      let mut last = j;
      while j < len && !is_sep(p[j]) {
        j += 1;
      }
      if j < len && j != last {
        last = j;
        while j < len && is_sep(p[j]) {
          j += 1;
        }
        if j < len && j != last {
          last = j;
          while j < len && !is_sep(p[j]) {
            j += 1;
          }
          if j == len {
            return path.into();
          }
          if j != last {
            root_end = (j + 1) as isize;
            offset = j + 1;
          }
        }
      }
    }
  } else if drive_letter(p[0]) && p[1] == ':' {
    root_end = if len > 2 && is_sep(p[2]) { 3 } else { 2 };
    offset = root_end as usize;
  }
  let mut end: isize = -1;
  let mut matched_slash = true;
  let mut i = len as isize - 1;
  while i >= offset as isize {
    if is_sep(p[i as usize]) {
      if !matched_slash {
        end = i;
        break;
      }
    } else {
      matched_slash = false;
    }
    i -= 1;
  }
  if end == -1 {
    if root_end == -1 {
      return ".".into();
    }
    end = root_end;
  }
  p[..end as usize].iter().collect()
}

/// `path.isAbsolute(path)`.
pub(crate) fn is_absolute(win: Win, path: &str) -> bool {
  let p: Vec<char> = path.chars().take(3).collect();
  match p.as_slice() {
    [] => false,
    [c, ..] if win.is_sep(*c) => true,
    [d, ':', s] if win.0 && drive_letter(*d) && win.is_sep(*s) => true,
    _ => false,
  }
}

/// Splits `p` on `path.sep`, as Babel's `split(path.sep)` does.
pub(crate) fn split_sep(win: Win, p: &str) -> Vec<&str> {
  p.split(win.sep()).collect()
}

/// A path from `std::fs::canonicalize` as Node's `fs.realpathSync` gives it: without Windows'
/// verbatim prefix (`\\?\C:\x` is `C:\x`, `\\?\UNC\server\share` is `\\server\share`).
pub(crate) fn strip_verbatim(p: &str) -> String {
  if let Some(rest) = p.strip_prefix(r"\\?\UNC\") {
    return format!(r"\\{rest}");
  }
  if let Some(rest) = p.strip_prefix(r"\\?\") {
    let b = rest.as_bytes();
    if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
      return rest.to_string();
    }
  }
  p.to_string()
}

/// What `realpath_with` learns of one path: `None` when it does not exist, `Some(None)` when it
/// is not a link, `Some(Some(target))` for a symlink (or a Windows junction) and its target.
pub(crate) type Probe<'a> = &'a dyn Fn(&str) -> Option<Option<String>>;

fn fs_probe(p: &str) -> Option<Option<String>> {
  let meta = std::fs::symlink_metadata(p).ok()?;
  if !meta.file_type().is_symlink() {
    return Some(None);
  }
  // Node stats the link first: a dangling one fails.
  std::fs::metadata(p).ok()?;
  let target = std::fs::read_link(p).ok()?;
  Some(Some(strip_verbatim(&target.to_string_lossy())))
}

/// `fs.realpathSync(p)` as Node's JavaScript implementation computes it, the one Babel's
/// `moduleResolve` calls: `path.resolve(p)`, then each component in turn, a symlink (or a
/// junction) replaced by its target. Other components stay as written, so Windows short names
/// (`RUNNER~1`) and letter case are kept, where `std::fs::canonicalize` expands and normalizes
/// them. `None` when a component is missing.
pub(crate) fn realpath(p: &Path) -> Option<PathBuf> {
  realpath_with(HOST, &cwd(), &p.to_string_lossy(), &fs_probe).map(PathBuf::from)
}

/// Node's `splitRoot`: the root of a resolved path, with its separators.
fn split_root(win: Win, p: &str) -> String {
  let b = p.as_bytes();
  let is_sep = |c: u8| c == b'/' || (win.0 && c == b'\\');
  let mut i = 0;
  if win.0 {
    if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
      i = 2;
    } else if b.len() >= 2 && is_sep(b[0]) && is_sep(b[1]) {
      // `\\server\share`
      let mut j = 2;
      let start = j;
      while j < b.len() && !is_sep(b[j]) {
        j += 1;
      }
      if j > start && j < b.len() {
        let k = j + 1;
        let mut e = k;
        while e < b.len() && !is_sep(b[e]) {
          e += 1;
        }
        if e > k {
          i = e;
        }
      }
    }
  }
  while i < b.len() && is_sep(b[i]) {
    i += 1;
  }
  p[..i].to_string()
}

pub(crate) fn realpath_with(win: Win, cwd: &str, p: &str, probe: Probe<'_>) -> Option<String> {
  let mut p = resolve(win, cwd, &[p]);
  let mut known_hard: Vec<String> = vec![];
  let mut current = split_root(win, &p);
  let mut base = current.clone();
  let mut pos = current.len();
  if win.0 {
    probe(&base)?;
    known_hard.push(base.clone());
  }
  let mut hops = 0;
  while pos < p.len() {
    let next = p[pos..].find(|c| win.is_sep(c)).map(|i| pos + i);
    let previous = current.clone();
    match next {
      None => {
        current.push_str(&p[pos..]);
        base = format!("{previous}{}", &p[pos..]);
        pos = p.len();
      },
      Some(r) => {
        current.push_str(&p[pos..=r]);
        base = format!("{previous}{}", &p[pos..r]);
        pos = r + 1;
      },
    }
    if known_hard.contains(&base) {
      continue;
    }
    let Some(target) = probe(&base)? else {
      known_hard.push(base.clone());
      continue;
    };
    hops += 1;
    if hops > 64 {
      return None;
    }
    let resolved_link = resolve(win, cwd, &[&previous, &target]);
    p = resolve(win, cwd, &[&resolved_link, &p[pos..]]);
    current = split_root(win, &p);
    base = current.clone();
    pos = current.len();
    if win.0 && !known_hard.contains(&base) {
      probe(&base)?;
      known_hard.push(base.clone());
    }
  }
  Some(p)
}

#[cfg(test)]
mod tests {
  use super::*;

  const P: Win = Win(false);
  const W: Win = Win(true);

  #[test]
  fn posix_matches_node() {
    // Expectations from Node's path.posix.
    assert_eq!(resolve(P, "/cwd", &["a/../b", "./c"]), "/cwd/b/c");
    assert_eq!(resolve(P, "/cwd", &["/x/", "y/"]), "/x/y");
    assert_eq!(resolve(P, "/", &[""]), "/");
    assert_eq!(relative(P, "/cwd", "/a/b/c", "/a/d"), "../../d");
    assert_eq!(relative(P, "/cwd", "/a/b", "/a/b/c/d.js"), "c/d.js");
    assert_eq!(relative(P, "/cwd", "/a/b", "/a/bc"), "../bc");
    assert_eq!(relative(P, "/cwd", "/", "/a"), "a");
    assert_eq!(relative(P, "/cwd", "/a", "/"), "..");
    assert_eq!(relative(P, "/cwd", "src", "/cwd/src/x.js"), "x.js");
    assert_eq!(dirname(P, "/a/b/"), "/a");
    assert_eq!(dirname(P, "a"), ".");
    assert_eq!(dirname(P, "//a"), "//");
    assert!(is_absolute(P, "/x") && !is_absolute(P, "C:\\x"));
  }

  #[test]
  fn win32_matches_node() {
    // Expectations from Node's path.win32 with process.cwd() D:\a\stylex.
    let cwd = r"D:\a\stylex";
    assert_eq!(
      resolve(W, cwd, &["/src/app/main.js"]),
      r"D:\src\app\main.js"
    );
    assert_eq!(resolve(W, cwd, &["src/x.js"]), r"D:\a\stylex\src\x.js");
    assert_eq!(resolve(W, cwd, &[r"c:\Users\x\..\y"]), r"c:\Users\y");
    assert_eq!(resolve(W, cwd, &["C:x"]), r"C:\x");
    assert_eq!(
      resolve(W, cwd, &[r"\\server\share\dir\..\f.js"]),
      r"\\server\share\f.js"
    );
    // Babel's debug names under a POSIX rootDir on Windows.
    assert_eq!(relative(W, cwd, "/src/app", "/src/app/main.js"), "main.js");
    assert_eq!(
      relative(W, cwd, "/src/app", "/src/app/components/main.js"),
      r"components\main.js"
    );
    // Case-insensitive, with `to` as written.
    assert_eq!(
      relative(W, cwd, r"d:\A\src", r"D:\a\Lib\c.js"),
      r"..\Lib\c.js"
    );
    assert_eq!(relative(W, cwd, r"C:\a", r"D:\b"), r"D:\b");
    assert_eq!(relative(W, cwd, r"C:\", r"C:\x\y"), r"x\y");
    assert_eq!(relative(W, cwd, r"C:\x\y", r"C:\"), r"..\..");
    assert_eq!(relative(W, cwd, r"\\s\sh\a", r"\\s\sh\b\c"), r"..\b\c");
    assert_eq!(dirname(W, r"C:\a\b.js"), r"C:\a");
    assert_eq!(dirname(W, r"C:\a"), r"C:\");
    assert_eq!(dirname(W, "C:a"), "C:");
    assert_eq!(dirname(W, "/src/app/main.js"), "/src/app");
    assert_eq!(dirname(W, r"\\s\sh\x"), r"\\s\sh\");
    assert!(is_absolute(W, r"C:\x") && is_absolute(W, "/x") && !is_absolute(W, "C:x"));
    assert_eq!(split_sep(W, "/src/app/main.js"), vec!["/src/app/main.js"]);
  }

  #[test]
  fn realpath_walks_links_like_node() {
    // A Windows runner: the temp dir under a short name, a junction to a real directory.
    let links: &[(&str, Option<&str>)] = &[
      (r"C:\", None),
      (r"C:\Users", None),
      (r"C:\Users\RUNNER~1", None),
      (r"C:\Users\RUNNER~1\Temp", None),
      (r"C:\Users\RUNNER~1\Temp\p", None),
      (
        r"C:\Users\RUNNER~1\Temp\p\link",
        Some(r"C:\Users\RUNNER~1\Temp\p\real"),
      ),
      (r"C:\Users\RUNNER~1\Temp\p\rel", Some(r"real")),
      (r"C:\Users\RUNNER~1\Temp\p\real", None),
      (r"C:\Users\RUNNER~1\Temp\p\real\lib", None),
      (r"C:\Users\RUNNER~1\Temp\p\real\lib\t.js", None),
    ];
    let probe = |s: &str| {
      links
        .iter()
        .find(|(p, _)| p.eq_ignore_ascii_case(s))
        .map(|(_, t)| t.map(String::from))
    };
    let cwd = r"D:\a";
    let real = r"C:\Users\RUNNER~1\Temp\p\real\lib\t.js";
    assert_eq!(
      realpath_with(W, cwd, r"C:\Users\RUNNER~1\Temp\p\link\lib\t.js", &probe).as_deref(),
      Some(real)
    );
    assert_eq!(
      realpath_with(W, cwd, "C:/Users/RUNNER~1/Temp/p/rel/lib/t.js", &probe).as_deref(),
      Some(real)
    );
    assert_eq!(
      realpath_with(W, cwd, r"C:\Users\RUNNER~1\Temp\p\real\missing.js", &probe),
      None
    );
    assert_eq!(split_root(W, r"\\srv\share\x"), r"\\srv\share\");
    assert_eq!(split_root(W, r"C:\x"), r"C:\");
    assert_eq!(split_root(P, "/x"), "/");
  }

  #[cfg(unix)]
  #[test]
  fn realpath_matches_node_on_this_machine() {
    let d = std::env::temp_dir().join(format!("oxs-realpath-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("real/lib")).unwrap();
    std::fs::write(d.join("real/lib/t.js"), "").unwrap();
    std::os::unix::fs::symlink(d.join("real"), d.join("link")).unwrap();
    std::os::unix::fs::symlink("real", d.join("rel")).unwrap();
    let want = std::fs::canonicalize(d.join("real/lib/t.js")).unwrap();
    for via in ["link/lib/t.js", "rel/lib/t.js", "real/lib/t.js"] {
      let got = realpath(&std::fs::canonicalize(&d).unwrap().join(via)).unwrap();
      assert_eq!(got, want, "{via}");
    }
    // Node resolves `..` before it reads links: `link/..` is the directory holding `link`.
    let got = realpath(
      &std::fs::canonicalize(&d)
        .unwrap()
        .join("link/../real/lib/t.js"),
    );
    assert_eq!(got.unwrap(), want);
    assert_eq!(realpath(&d.join("real/missing.js")), None);
    let _ = std::fs::remove_dir_all(&d);
  }

  #[test]
  fn verbatim_prefixes_are_dropped() {
    assert_eq!(strip_verbatim(r"\\?\D:\a\stylex\x.js"), r"D:\a\stylex\x.js");
    assert_eq!(
      strip_verbatim(r"\\?\UNC\server\share\x"),
      r"\\server\share\x"
    );
    assert_eq!(strip_verbatim(r"\\?\Volume{1}\x"), r"\\?\Volume{1}\x");
    assert_eq!(strip_verbatim("/private/var/x"), "/private/var/x");
    // What the CI run printed: a verbatim canonical path, relativized from a normal one.
    let cwd = r"D:\a\stylex";
    let to = strip_verbatim(r"\\?\D:\a\stylex\fixtures\strip\tokens.stylex.js");
    assert_eq!(
      relative(W, cwd, r"D:\a\stylex\fixtures\strip", &to),
      "tokens.stylex.js"
    );
  }
}
