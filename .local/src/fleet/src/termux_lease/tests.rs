//! termux-lease against scripted ssh calls (the bats suite it replaced: plan golden-lecun P3, ar-9872).

use super::*;
use fleet_base::test_util::calls::Script;
use fleet_base::test_util::Scratch;

const STATUS: &str = "origin: razer-laptop holds it until 12:00";

fn list(hs: &[&str]) -> Vec<String> {
    hs.iter().map(|h| h.to_string()).collect()
}

/// A script where HOST is a host ssh cannot reach.
fn unreachable(s: &Script, host: &str) {
    s.on(
        &format!(" {host} PATH="),
        255,
        "",
        "ssh: connect to host timed out\n",
    );
}

/// Typed lines in place of the terminal.
struct Typed<'a>(&'a [u8]);

impl Answers for Typed<'_> {
    fn line(&mut self, out: &mut dyn Write, prompt: &str) -> Option<String> {
        ask(&mut self.0, out, prompt)
    }

    fn yes(&mut self, question: &str) -> bool {
        self.line(&mut std::io::sink(), question).as_deref() == Some("y")
    }
}

fn pin_with(typed: &str) -> (i32, String) {
    let mut input = Typed(typed.as_bytes());
    let mut out = Vec::new();
    let rc = pin(&list(&["workstation", "razer"]), &mut input, &mut out);
    (rc, String::from_utf8(out).unwrap())
}

fn homes(s: &Script) {
    s.ok(
        "fleet-lease homes",
        "razer-laptop 12:00\ncachyos-x8664-main\n",
    );
    s.ok("fleet-lease status", STATUS);
}

#[test]
fn status_asks_the_first_host_that_answers_and_says_which() {
    let s = Script::new();
    unreachable(&s, "workstation");
    s.ok("fleet-lease status", &format!("{STATUS}\n"));
    let mut out = Vec::new();
    assert_eq!(status(&list(&["workstation", "razer"]), &mut out), 0);
    assert_eq!(
        String::from_utf8(out).unwrap(),
        format!("via razer:\n{STATUS}\n")
    );
    let log = s.log();
    assert_eq!(
        log.last().unwrap(),
        r#"ssh -o ConnectTimeout=6 -o ServerAliveInterval=6 -o ServerAliveCountMax=2 -o BatchMode=yes -o StrictHostKeyChecking=accept-new razer PATH="$HOME/.local/bin:$PATH" timeout 120 fleet-lease status"#
    );
}

#[test]
fn status_with_no_host_answering_fails() {
    let s = Script::new();
    unreachable(&s, "workstation");
    unreachable(&s, "razer");
    let mut out = Vec::new();
    assert_eq!(status(&list(&["workstation", "razer"]), &mut out), 1);
    assert!(out.is_empty());
    assert_eq!(s.count("ssh "), 2);
}

#[test]
fn a_host_that_answers_with_a_failure_is_reported_not_skipped() {
    let s = Script::new();
    s.on(
        "fleet-lease status",
        2,
        STATUS,
        "fleet-lease: store unreachable\n",
    );
    let mut out = Vec::new();
    assert_eq!(status(&list(&["workstation", "razer"]), &mut out), 2);
    assert!(String::from_utf8(out)
        .unwrap()
        .starts_with("via workstation:"));
    assert_eq!(s.count(" razer "), 0);
}

#[test]
fn the_host_list_skips_comments_and_blank_lines() {
    let d = Scratch::new("termux-hosts");
    let f = d.0.join("hosts");
    std::fs::write(
        &f,
        "# first that answers\n\nworkstation\n  razer  # the laptop\n",
    )
    .unwrap();
    assert_eq!(hosts(&f).unwrap(), list(&["workstation", "razer"]));
    assert!(hosts(&d.0.join("none")).is_err());
}

#[test]
fn pin_picks_a_home_and_pins_it_after_a_yes() {
    let s = Script::new();
    s.ok(
        "fleet-lease pin",
        "fleet-lease: pinned the fleet lease to cachyos-x8664-main\n",
    );
    homes(&s);
    let (rc, out) = pin_with("2\ny\n");
    assert_eq!(rc, 0, "{out}");
    assert!(out.contains("  2) cachyos-x8664-main\n"), "{out}");
    assert!(out.contains("now, via workstation:"), "{out}");
    assert!(
        out.contains("pinned the fleet lease to cachyos-x8664-main"),
        "{out}"
    );
    assert_eq!(s.count("timeout 120 fleet-lease pin cachyos-x8664-main"), 1);
    // the new status follows the pin
    assert!(s.log().last().unwrap().ends_with("fleet-lease status"));
}

#[test]
fn pin_pins_nothing_without_a_yes_or_on_quit() {
    for typed in ["1\nn\n", "1\n", "q\n", "\n"] {
        let s = Script::new();
        homes(&s);
        let (rc, out) = pin_with(typed);
        assert_eq!(rc, 0, "{typed:?}");
        assert!(out.ends_with("nothing pinned\n"), "{out}");
        assert_eq!(s.count(" pin "), 0);
    }
}

#[test]
fn pin_refuses_a_typed_name_a_remote_shell_would_read() {
    for name in ["razer;reboot", "-oProxyCommand=x", "a b"] {
        let s = Script::new();
        homes(&s);
        let (rc, _) = pin_with(&format!("o\n{name}\ny\n"));
        assert_eq!(rc, 1, "{name}");
        assert_eq!(s.count(" pin "), 0);
    }
    assert!(host_name("razer-laptop.tail1.ts.net"));
}

#[test]
fn pin_refuses_a_choice_off_the_list_and_stops_at_end_of_input() {
    let s = Script::new();
    homes(&s);
    assert_eq!(pin_with("3\ny\n").0, 1);
    assert_eq!(pin_with("").0, 1);
    assert_eq!(s.count(" pin "), 0);
}

#[test]
fn pin_fails_when_fleet_lease_pin_refuses() {
    let s = Script::new();
    s.on("fleet-lease pin", 1, "", "fleet-lease: refused\n");
    homes(&s);
    let (rc, out) = pin_with("1\ny\n");
    assert_eq!(rc, 1, "{out}");
    assert_eq!(s.count("fleet-lease pin razer-laptop"), 1);
    // no status after a refused pin
    assert!(s.log().last().unwrap().contains(" pin "));
}

#[test]
fn pin_stops_when_homes_fails() {
    let s = Script::new();
    s.on("fleet-lease homes", 3, "", "");
    assert_eq!(pin_with("1\ny\n").0, 1);
    assert_eq!(s.count("fleet-lease status"), 0);
}

#[test]
fn install_writes_two_shortcuts_that_run_this_binary() {
    let d = Scratch::new("termux-shortcuts");
    let exe = d.0.join("bin/termux-lease");
    let mut out = Vec::new();
    write_shortcuts(&d.0.join("shortcuts"), &exe, &mut out).unwrap();
    for verb in ["status", "pin"] {
        let f = d.0.join(format!("shortcuts/lease-{verb}"));
        let body = std::fs::read_to_string(&f).unwrap();
        assert_eq!(
            body,
            format!("#!{TERMUX_BASH}\nexec \"{}\" {verb}\n", exe.display())
        );
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&f).unwrap().permissions().mode() & 0o777,
            0o755
        );
    }
    assert_eq!(String::from_utf8(out).unwrap().lines().count(), 2);
}
