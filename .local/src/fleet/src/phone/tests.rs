use super::setup::{authorize, write_hosts, yes};
use super::*;
use fleet_base::test_util::Scratch;

#[test]
fn bins_file_parses_in_order_and_skips_comments() {
    let got = parse_bins("# c\nnotes-cli notes\n\nfleet termux-lease\n").unwrap();
    assert_eq!(got.len(), 2);
    assert_eq!(
        got[1],
        Bin {
            crate_dir: "fleet".into(),
            name: "termux-lease".into()
        }
    );
}

#[test]
fn a_bad_line_is_named() {
    for bad in ["fleet", "fleet a b", "fleet a;rm"] {
        assert!(parse_bins(bad).unwrap_err().contains(bad), "{bad}");
    }
}

#[test]
fn pick_takes_listed_names_only() {
    let all = parse_bins("fleet a\nfleet b\n").unwrap();
    assert_eq!(pick(&all, &[]).unwrap().len(), 2);
    assert_eq!(pick(&all, &["b".into()]).unwrap()[0].name, "b");
    assert!(pick(&all, &["c".into()])
        .unwrap_err()
        .contains("not in the bins file: c"));
}

#[test]
fn answers_fall_back_to_the_default() {
    assert!(yes(Some("Yes"), false));
    assert!(!yes(Some("n"), true));
    assert!(yes(Some(""), true));
    assert!(!yes(None, false));
}

#[test]
fn authorize_is_idempotent_and_private() {
    let s = Scratch::new("phone-1");
    let f = s.0.join(".ssh/authorized_keys");
    assert!(authorize(&f, "ssh-ed25519 AAA me").unwrap());
    assert!(!authorize(&f, "ssh-ed25519 AAA me").unwrap());
    assert!(authorize(&f, "ssh-ed25519 BBB you").unwrap());
    assert_eq!(
        std::fs::read_to_string(&f).unwrap(),
        "ssh-ed25519 AAA me\nssh-ed25519 BBB you\n"
    );
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(
        std::fs::metadata(&f).unwrap().permissions().mode() & 0o777,
        0o600
    );
}

#[test]
fn the_host_list_is_one_a_line() {
    let s = Scratch::new("phone-2");
    let f = s.0.join("c/hosts");
    assert_eq!(write_hosts(&f, &["ws", "razer"]).unwrap(), "ws\nrazer\n");
}
