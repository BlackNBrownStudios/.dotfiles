//! Which process, by its argv, is a wait on an event outside the session: GitHub's, the journal's or a
//! systemd unit's. waits.rs self_wait asks it of each process under a session's claude.

/// True when argv `a` waits on an event outside the session: a `gh event listen`, a `journalctl`
/// that follows, a `systemctl` start, restart, wait or `--wait` (it lives until the unit's job or the unit
/// ends), or a `systemd-run` that waits on its unit, never a `--scope`, which only wraps a command
/// (ar-13287).
pub(super) fn event_wait(a: &[String]) -> bool {
    let Some((cmd, args)) = a.split_first() else {
        return false;
    };
    match cmd.rsplit('/').next().unwrap_or(cmd) {
        // past a global flag: gh -R o/r event listen
        "gh" => args.windows(2).any(|w| w[0] == "event" && w[1] == "listen"),
        "journalctl" => args.iter().any(|x| x == "--follow" || short_follow(x)),
        "systemctl" => args
            .iter()
            .any(|x| ["wait", "--wait", "start", "restart"].contains(&x.as_str())),
        "systemd-run" => {
            let has = |o: &str| args.iter().any(|x| x == o);
            !has("--scope") && ["--wait", "--pipe", "--pty"].into_iter().any(has)
        }
        _ => false,
    }
}

/// True when `arg` is a cluster of journalctl's short options with `f` in it (`-f`, `-fu`, `-xef`).
/// The cluster ends at an option that takes a value, whose rest is that value: `-uf` names unit f.
fn short_follow(arg: &str) -> bool {
    let Some(opts) = arg.strip_prefix('-').filter(|o| !o.starts_with('-')) else {
        return false;
    };
    opts.chars()
        .take_while(|c| !"bcDFgiMnopStTuU".contains(*c))
        .any(|c| c == 'f')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_wait_reads_a_journal_follow_and_a_systemd_wait() {
        let a = |s: &str| s.split_whitespace().map(str::to_string).collect::<Vec<_>>();
        for cmd in [
            "journalctl -f",
            "/usr/bin/journalctl --user -u fleet-state.service -n 0 -f",
            "journalctl -fu x.service",
            "journalctl -xef",
            "journalctl --follow --unit=x",
            "systemctl --user start --wait x.service",
            "systemctl is-system-running --wait",
            "systemctl --user wait x.service",
            "/usr/bin/systemctl --user restart x.service",
            "systemd-run --user --wait make",
        ] {
            assert!(event_wait(&a(cmd)), "{cmd}");
        }
        // a read that ends by itself, a unit named f, a command that only names the wait
        for cmd in [
            "journalctl -u x.service -n 50",
            "journalctl -uf",
            "journalctl --file x",
            "systemctl status x.service",
            "systemctl list-units",
            "systemd-run --user --scope --expand-environment=no cargo build --wait",
            "systemd-run --user make",
            "grep journalctl -f notes",
            "vim journalctl -f",
            "sleep 60",
            "",
        ] {
            assert!(!event_wait(&a(cmd)), "{cmd}");
        }
    }
}
