//! The telemetry checks, one module each, all in the `fleet-checks` binary: `.local/bin/<check>`
//! links to it, and the name it runs under picks the check, so every caller (a systemd unit, a
//! Sentinel watch, hub-core) keeps calling the check by its own name. `fleet-checks <check> ...`
//! runs one by name too. Each was a bash program in `.local/bin` (plan pasted-content-id-4566 P19).

pub mod agent_web_exit;
pub mod alertmanager_fleet;
pub mod boot_cause;
pub mod human_backlog;
pub mod pool_failures;
pub mod provider_status;
pub mod runner_dark;
mod store_churn;
pub mod store_sync_age;
pub mod tailnet_key_expiry;
pub mod token_expiry;
pub mod user_units_failed;

/// This binary's own name: run under it, the first argument names the check.
pub const BIN: &str = "fleet-checks";

/// The Prometheus endpoint prom.sh falls back to when CC_PROM_URL is set nowhere: it never answers, so a
/// check names the gap, and a test's curl stub answers for it (boot-cause, runner-host-dark).
pub(crate) const PROM_FALLBACK: &str = "https://prometheus.example.com";

/// Each check's name, the `.local/bin` link it runs under, and its entry: the arguments after the
/// name, and the exit code.
pub const CHECKS: &[(&str, crate::front::Verb)] = &[
    ("agent-web-exit", agent_web_exit::cli),
    ("alertmanager-fleet", alertmanager_fleet::cli),
    ("boot-cause", boot_cause::cli),
    ("human-backlog", human_backlog::cli),
    ("pool-test-failures", pool_failures::cli),
    ("provider-status", provider_status::cli),
    ("runner-host-dark", runner_dark::cli),
    ("store-sync-age", store_sync_age::cli),
    ("tailnet-key-expiry", tailnet_key_expiry::cli),
    ("token-expiry", token_expiry::cli),
    ("user-units-failed", user_units_failed::cli),
];

/// The check a call names: by the file name it ran under (`arg0`), or under [`BIN`] by its first
/// argument, which is then not the check's. `Err` is the usage line.
pub fn pick(
    arg0: &str,
    args: &[String],
) -> Result<(&'static str, crate::front::Verb, usize), String> {
    let name = std::path::Path::new(arg0)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(arg0);
    let (name, skip) = if name == BIN {
        (args.first().map(String::as_str).unwrap_or(""), 1)
    } else {
        (name, 0)
    };
    CHECKS
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(n, f)| (*n, *f, skip))
        .ok_or_else(|| {
            let names: Vec<_> = CHECKS.iter().map(|(n, _)| *n).collect();
            format!(
                "usage: {BIN} <check> [args...], or run it as the check; checks: {}",
                names.join(" ")
            )
        })
}

/// The binary's `main`: `--version` prints the version line of the name it runs under (`bash
/// none`), and every other call is that check's, with the arguments as text.
#[cfg(feature = "front")]
pub fn main() -> ! {
    let mut args: Vec<String> = std::env::args_os()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let arg0 = if args.is_empty() {
        String::new()
    } else {
        args.remove(0)
    };
    if args.len() == 1 && args[0] == "--version" {
        let name = std::path::Path::new(&arg0)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(BIN);
        let name = CHECKS
            .iter()
            .find(|(n, _)| *n == name)
            .map_or(BIN, |(n, _)| *n);
        println!("{}", crate::front::version_line(name));
        std::process::exit(0);
    }
    match pick(&arg0, &args) {
        Ok((_, run, skip)) => std::process::exit(run(&args[skip..])),
        Err(usage) => {
            eprintln!("{usage}");
            std::process::exit(fleet_base::EX_USAGE)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_name_picks_its_check_and_the_binary_name_takes_the_first_argument() {
        let args = vec!["record".to_string()];
        let (n, _, skip) = pick("/home/u/.local/bin/boot-cause", &args).unwrap();
        assert_eq!((n, skip), ("boot-cause", 0));
        let args = vec!["token-expiry".to_string(), "--require".to_string()];
        let (n, _, skip) = pick("fleet-checks", &args).unwrap();
        assert_eq!((n, skip), ("token-expiry", 1));
        assert!(pick("fleet-checks", &[]).is_err());
        assert!(pick("nope", &[]).is_err());
    }
}
