//! The board door's owner check (ar-9810): a machine filing that names its cause or PR is refused
//! (exit 3) while a live queue item owns either, and files when none does or the queue cannot say.

use super::*;
use std::os::unix::fs::PermissionsExt;

/// A stand-in agent-queue that writes the argv it was asked with to `asked` in the vault and
/// exits `rc`: 3 says item `fix-item` owns the first thing asked about, 0 that nothing does.
fn queue(v: &Vault, rc: i32) -> String {
    let bin = v.root.join(format!("agent-queue-{rc}"));
    let asked = v.root.join("asked");
    let script = format!(
        "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\n[ {rc} = 3 ] && printf '%s\\tfix-item\\trunning\\t\\n' \"$3\"\nexit {rc}\n",
        asked.display()
    );
    fs::write(&bin, script).unwrap();
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
    // Another test's fork can still hold the stub's write fd (ETXTBSY): the owner check would
    // warn "not checked" and file. Its warm-up run writes `asked`, so that file goes after it.
    crate::config::test_exec_ready(&bin, &[]);
    fs::remove_file(&asked).unwrap();
    bin.to_string_lossy().into_owned()
}

/// The argv the stand-in was last asked with, one word a line; empty when it was not asked.
fn asked(v: &Vault) -> String {
    fs::read_to_string(v.root.join("asked")).unwrap_or_default()
}

/// fleet-bench's own shell keying its row by `cause`, asking `queue`.
fn bench(cause: &str, queue: Option<String>) -> Writer {
    Writer {
        queue,
        ..Writer::of(None, None, Some("fleet-bench".into()), None, &[], false)
            .triage(Triage::Off)
            .caused(Some(cause))
            .unwrap()
    }
}

fn board(v: &Vault) -> String {
    fs::read_to_string(v.root.join("projects/scratch/README.md")).unwrap_or_default()
}

fn add(v: &Vault, w: &Writer, text: &str) -> i32 {
    intake::file(
        &v.p,
        &v.log,
        "scratch",
        text,
        &brief(),
        None,
        None,
        Lane::Agent,
        w,
        None,
    )
    .unwrap()
}

const RED: &str = "fix(ci): the PR checks are red #size/s #high #why/red-main";

#[test]
fn a_filing_whose_cause_a_live_item_owns_is_refused_and_names_the_rows_of_that_cause() {
    let v = vault("owner-cause", "", "");
    // A done row of the same cause, the one a promoted item names as its row.
    assert_eq!(add(&v, &bench("red:abc", None), RED), 0);
    let path = v.root.join("projects/scratch/README.md");
    let done = board(&v)
        .replace("- [ ] fix(ci)", "- [x] fix(ci)")
        .replace("<!-- cause:", "<!-- id:sc-7 cause:");
    fs::write(&path, &done).unwrap();
    let w = Writer {
        from: Some("me".into()),
        ..bench("red:abc", Some(queue(&v, 3)))
    };
    assert_eq!(add(&v, &w, RED), 3, "a live item owns the cause");
    assert_eq!(board(&v), done, "a refused filing writes nothing");
    let a = asked(&v);
    for want in [
        "owner-check",
        "--self\nme",
        "--cause\nred:abc",
        "--row\nscratch:sc-7",
    ] {
        assert!(a.contains(want), "{want} not asked: {a}");
    }
}

#[test]
fn a_filing_whose_pr_a_live_item_owns_is_refused() {
    let v = vault("owner-pr", "", "");
    let w = bench("red:pr", Some(queue(&v, 3)))
        .for_pr(Some("BlackNBrownStudios/.dotfiles#5902"))
        .unwrap();
    assert_eq!(add(&v, &w, RED), 3);
    assert!(!board(&v).contains("fix(ci)"), "{}", board(&v));
    assert!(
        asked(&v).contains("--pr\nBlackNBrownStudios/.dotfiles#5902"),
        "{}",
        asked(&v)
    );
}

#[test]
fn a_filing_no_live_item_owns_files() {
    // Negative control: the same filing, a queue that says no owner.
    let v = vault("owner-none", "", "");
    assert_eq!(add(&v, &bench("red:abc", Some(queue(&v, 0))), RED), 0);
    assert!(board(&v).contains("fix(ci)"), "{}", board(&v));
    assert!(asked(&v).contains("--cause\nred:abc"), "{}", asked(&v));
}

#[test]
fn a_queue_that_cannot_answer_is_warned_about_and_the_row_files() {
    let v = vault("owner-broken", "", "");
    assert_eq!(add(&v, &bench("red:abc", Some(queue(&v, 1))), RED), 0);
    let missing = bench("red:def", Some("/nonexistent/agent-queue".into()));
    assert_eq!(
        add(
            &v,
            &missing,
            "fix(ci): another red #size/s #high #why/red-main"
        ),
        0
    );
    assert_eq!(board(&v).matches("fix(ci)").count(), 2, "{}", board(&v));
}

#[test]
fn a_person_or_a_filing_with_no_cause_or_pr_is_never_asked() {
    let v = vault("owner-person", "", "");
    let person = Writer {
        person: true,
        ..bench("red:abc", Some(queue(&v, 3)))
    };
    assert_eq!(add(&v, &person, RED), 0, "the human's own words file");
    let plain = Writer {
        queue: Some(queue(&v, 3)),
        ..Writer::human()
    };
    assert_eq!(
        add(
            &v,
            &plain,
            "fix(ci): a red with no cause #size/s #high #why/red-main"
        ),
        0
    );
    assert_eq!(asked(&v), "", "nothing asked the queue");
}

#[test]
fn a_pr_flag_takes_owner_repo_number_only() {
    for bad in [
        "5902",
        "owner/repo",
        "owner/repo#x",
        "a/b/c#1",
        "own er/repo#1",
    ] {
        assert!(Writer::human().for_pr(Some(bad)).is_err(), "{bad} taken");
    }
    assert!(Writer::human().for_pr(Some("o/r#1")).is_ok());
}
