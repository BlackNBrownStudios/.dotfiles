//! Paths as bash reads them: whether one is a link or there at all, where it leads, and its parent's
//! text.

use std::fs;
use std::path::{Path, PathBuf};

/// `[ -L p ]`.
pub fn is_link(p: impl AsRef<Path>) -> bool {
    fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink())
}

/// `[ -e p ] || [ -L p ]`: something is there, a dangling link included.
pub fn present(p: impl AsRef<Path>) -> bool {
    let p = p.as_ref();
    p.exists() || is_link(p)
}

/// `readlink -f`: every link followed; the last part may be missing.
pub fn readlink_f(p: &Path) -> Option<PathBuf> {
    if let Ok(c) = p.canonicalize() {
        return Some(c);
    }
    let mut p = p.to_path_buf();
    for _ in 0..40 {
        // mechanism: the kernel's own link-hop limit (MAXSYMLINKS)
        match fs::read_link(&p) {
            Ok(t) => p = p.parent().map_or(t.clone(), |d| d.join(&t)),
            Err(_) => break,
        }
    }
    Some(p.parent()?.canonicalize().ok()?.join(p.file_name()?))
}

/// `${rest%/*}`: everything before the last `/`, the whole when there is none.
pub fn strip_last(p: &str) -> &str {
    p.rfind('/').map_or(p, |i| &p[..i])
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::Scratch;
    use std::os::unix::fs::symlink;

    #[test]
    fn readlink_f_resolves_a_missing_last_part_and_a_dangling_link() {
        let s = Scratch::new("readlink");
        assert_eq!(readlink_f(&s.0.join("x")).unwrap(), s.0.join("x"));
        symlink(s.0.join("target"), s.0.join("l")).unwrap();
        assert_eq!(readlink_f(&s.0.join("l")).unwrap(), s.0.join("target"));
        assert_eq!(readlink_f(&s.0.join("no/such/x")), None);
    }
}
