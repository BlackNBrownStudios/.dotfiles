//! `agent-ask store unset`: remove some keys' lines from an ask file in one locked rewrite, so a
//! stale value cannot outlive its verdict, through set.rs's lock and rewrite.

use super::set::{locked, rewrite};
use std::io;
use std::path::Path;

/// `text` without the lines `key: ...` for each of `keys` (the key is what precedes the first
/// `": "`); every other line is kept, a body line and a key written without its space too, and the
/// last line ends in a newline.
pub fn without_keys(text: &str, keys: &[String]) -> String {
    let mut lines: Vec<&str> = text.split('\n').collect();
    if lines.last() == Some(&"") {
        lines.pop();
    }
    let mut out = String::with_capacity(text.len());
    for line in lines {
        let dropped = line
            .split_once(": ")
            .is_some_and(|(k, _)| keys.iter().any(|d| d == k));
        if !dropped {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// Rewrite `file` without `keys`' lines. `held`: the caller already holds the directory's lock.
pub fn drop_keys(file: &Path, keys: &[String], held: bool) -> io::Result<()> {
    locked(file, held, || {
        rewrite(file, |text| {
            without_keys(&String::from_utf8_lossy(text), keys).into_bytes()
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::Scratch;
    use std::fs;

    fn keys(k: &[&str]) -> Vec<String> {
        k.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn drops_those_keys_lines_and_keeps_every_other() {
        let text = "id: A1\nstatus: pending\nassume_at: 2026-12-05T10:00:00Z\nverdict: hold\nnote: keeps assume_at: inside a value\nassume_at:no-space\n";
        assert_eq!(
            without_keys(text, &keys(&["verdict"])),
            "id: A1\nstatus: pending\nassume_at: 2026-12-05T10:00:00Z\nnote: keeps assume_at: inside a value\nassume_at:no-space\n"
        );
        assert_eq!(
            without_keys(text, &keys(&["assume_at", "status", "verdict"])),
            "id: A1\nnote: keeps assume_at: inside a value\nassume_at:no-space\n"
        );
        assert_eq!(without_keys("a: 1\nb: 2", &keys(&["x"])), "a: 1\nb: 2\n");
        assert_eq!(without_keys("a: 1\n", &keys(&["a"])), "");
    }

    #[test]
    fn the_rewrite_is_in_place_with_no_temp_file_and_the_same_mode() {
        let s = Scratch::new("ask-drop");
        let f = s.0.join("A1.md");
        fs::write(&f, "id: A1\nverdict: hold\n").unwrap();
        fs::set_permissions(&f, std::os::unix::fs::PermissionsExt::from_mode(0o640)).unwrap();
        drop_keys(&f, &keys(&["verdict"]), false).unwrap();
        assert_eq!(fs::read_to_string(&f).unwrap(), "id: A1\n");
        let mut names: Vec<_> = fs::read_dir(&s.0)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        assert_eq!(names, [".lock", "A1.md"]);
        let mode =
            std::os::unix::fs::PermissionsExt::mode(&fs::metadata(&f).unwrap().permissions());
        assert_eq!(mode & 0o777, 0o640);
        drop_keys(&f, &keys(&["id"]), true).unwrap();
        assert_eq!(fs::read_to_string(&f).unwrap(), "");
    }

    #[test]
    fn a_missing_ask_is_an_error_and_leaves_nothing_behind() {
        let s = Scratch::new("ask-drop-missing");
        assert!(drop_keys(&s.0.join("nope.md"), &keys(&["a"]), false).is_err());
        assert_eq!(fs::read_dir(&s.0).unwrap().count(), 1, "only the lock");
    }
}
