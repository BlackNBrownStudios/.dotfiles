//! `agent-core fleet-pulse enroll`: put one machine on the fleet board. A check-in is `curl -K
//! <config>` run by the machine's own timer, so a host with none of our tools needs only curl; this
//! verb writes that config and prints the lines to paste for the machine's init system.
//!
//! - `enroll [--name N] [--group G] [--gatus URL] [--token-file F|-] [--os linux|macos|termux]
//!   [--out FILE] [--probe-only]`: name defaults to the short hostname (mapped by FLEET_NAME_MAP), group
//!   to homelab, URL to GATUS_BASE and the token file to ~/.config/fleet-pulse/token, each also
//!   read from the environment, then from ~/.config/fleet-pulse/env.
//!
//! `--out` is required for another machine's config: one for another OS, or for another key than the
//! config here already has, would make this machine check in as that one.
//!
//! It probes first: gatus answers an unknown key with 404 and a check-in never fails its caller, so
//! a wrong name or group installs cleanly and then reports nothing, forever. No 200, no config and
//! no lines; the reply's code is printed either way.

use super::usage;
use fleet_base::var;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

const SERVICE: &str = include_str!("../../../../../.config/systemd/user/fleet-pulse.service");
const TIMER: &str = include_str!("../../../../../.config/systemd/user/fleet-pulse.timer");
// mechanism: the same one-minute cadence as the systemd timer (OnCalendar in TIMER), so a Mac and a Linux host go stale alike
const MAC_INTERVAL: u32 = 60;
const LABEL: &str = "com.kblack.fleet-pulse";

/// The systems a check-in is set up on, by the name `--os` takes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Os {
    Linux,
    Macos,
    Termux,
}

impl Os {
    const ALL: [Os; 3] = [Os::Linux, Os::Macos, Os::Termux];

    fn name(self) -> &'static str {
        match self {
            Os::Linux => "linux",
            Os::Macos => "macos",
            Os::Termux => "termux",
        }
    }

    fn named(s: &str) -> Result<Os, String> {
        Os::ALL
            .into_iter()
            .find(|o| o.name() == s)
            .ok_or_else(|| format!("--os '{s}' is not linux, macos or termux"))
    }
}

#[derive(Default)]
struct Opts {
    name: String,
    group: String,
    gatus: String,
    token_file: String,
    os: String,
    out: String,
    probe_only: bool,
}

pub fn run(args: &[String]) -> i32 {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    match a.split_first() {
        Some((&"enroll", rest)) => match parse(rest).and_then(|o| enroll(o, "curl")) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("fleet-pulse: {e}");
                1
            }
        },
        _ => usage("fleet-pulse: enroll [--name N] [--group G] [--gatus URL] [--token-file F|-] [--os linux|macos|termux] [--out FILE] [--probe-only]"),
    }
}

fn parse(a: &[&str]) -> Result<Opts, String> {
    let mut o = Opts::default();
    let mut it = a.iter();
    while let Some(&flag) = it.next() {
        if flag == "--probe-only" {
            o.probe_only = true;
            continue;
        }
        let v = it
            .next()
            .ok_or(format!("{flag} needs a value"))?
            .to_string();
        match flag {
            "--name" => o.name = v,
            "--group" => o.group = v,
            "--gatus" => o.gatus = v,
            "--token-file" => o.token_file = v,
            "--os" => o.os = v,
            "--out" => o.out = v,
            _ => return Err(format!("unknown argument {flag}")),
        }
    }
    Ok(o)
}

/// `~/.config/fleet-pulse/<file>`.
fn conf_path(home: &Path, file: &str) -> PathBuf {
    home.join(".config/fleet-pulse").join(file)
}

/// The value of `key` in the shell-style env file: `KEY=v`, `export KEY="v"` or `: "${KEY:=v}"`.
fn env_value(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|l| {
        let l = l.trim();
        if l.starts_with('#') {
            return None;
        }
        let l = l
            .trim_start_matches(':')
            .trim()
            .trim_start_matches("export ")
            .trim();
        let l = l.trim_matches('"');
        let l = l
            .strip_prefix("${")
            .and_then(|s| s.strip_suffix('}'))
            .unwrap_or(l);
        let rest = l.strip_prefix(key)?;
        let v = rest.strip_prefix(":=").or_else(|| rest.strip_prefix('='))?;
        let v = v.split_once(" #").map_or(v, |(a, _)| a).trim();
        Some(v.trim_matches('"').trim_matches('\'').to_string())
    })
}

/// The fleet key of a host: its short hostname in kebab-case, or what FLEET_NAME_MAP
/// (`<hostname>=<key> ...`) renames it to (a key that predates hostname naming).
fn host_key(uname: &str, map: &str) -> String {
    let short = uname.trim().split('.').next().unwrap_or("");
    let key: String = short
        .to_lowercase()
        .replace('_', "-")
        .chars()
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '-')
        .collect();
    map.split_whitespace()
        .filter_map(|p| p.split_once('='))
        .find(|(h, _)| *h == key)
        .map_or(key, |(_, k)| k.to_string())
}

fn kebab(what: &str, v: &str) -> Result<(), String> {
    if v.is_empty()
        || v.chars()
            .any(|c| !(c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'))
    {
        return Err(format!("{what} '{v}' must be kebab-case, [a-z0-9-] only (the bars match a space-separated roster)"));
    }
    Ok(())
}

/// The curl config one check-in runs: POST the success heartbeat for `<group>_<name>`.
fn curl_conf(gatus: &str, group: &str, name: &str, token: &str) -> Result<String, String> {
    let bad = |s: &str| {
        s.chars()
            .any(|c| c.is_control() || c == '"' || c == '\\' || c == ' ')
    };
    if bad(gatus) || bad(token) || token.is_empty() {
        return Err(
            "the URL and the token must be non-empty with no space, quote or backslash".into(),
        );
    }
    Ok(format!(
        "# fleet-pulse check-in: curl -K this file. Written by agent-core fleet-pulse enroll; holds the token.\n\
         url = \"{}/api/v1/endpoints/{group}_{name}/external?success=true\"\n\
         request = \"POST\"\n\
         header = \"Authorization: Bearer {token}\"\n\
         max-time = 10\n\
         silent\n\
         output = \"/dev/null\"\n\
         write-out = \"fleet-pulse: {group}_{name} HTTP %{{http_code}}\\n\"\n",
        gatus.trim_end_matches('/')
    ))
}

/// The HTTP code in a check-in's `write-out` line.
fn reply_code(out: &str) -> Option<u32> {
    out.rsplit_once("HTTP ")?.1.trim().parse().ok()
}

fn write_private(p: &Path, body: &str) -> Result<(), String> {
    if let Some(d) = p.parent() {
        fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
    }
    agent_core::files::replace_private(p, body.as_bytes())
        .map_err(|e| format!("{}: {e}", p.display()))
}

fn detect_os() -> Os {
    if !var("TERMUX_VERSION").is_empty() || Path::new("/data/data/com.termux/files/usr").is_dir() {
        Os::Termux
    } else if cfg!(target_os = "macos") {
        Os::Macos
    } else {
        Os::Linux
    }
}

/// The lines to paste on the machine, its config at `conf`.
fn paste_lines(os: Os) -> String {
    // the target's own home: the lines run there, not on the machine that wrote them
    let conf = "$HOME/.config/fleet-pulse/curl.conf";
    match os {
        Os::Linux => format!(
            "mkdir -p ~/.config/systemd/user\n\
             cat > ~/.config/systemd/user/fleet-pulse.service <<'UNIT'\n{SERVICE}UNIT\n\
             cat > ~/.config/systemd/user/fleet-pulse.timer <<'UNIT'\n{TIMER}UNIT\n\
             loginctl enable-linger \"$USER\" || true\n\
             systemctl --user daemon-reload && systemctl --user enable --now fleet-pulse.timer\n"
        ),
        Os::Macos => format!(
            "mkdir -p ~/Library/LaunchAgents\n\
             cat > ~/Library/LaunchAgents/{LABEL}.plist <<'PLIST'\n\
             <?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
             <plist version=\"1.0\"><dict>\n\
             <key>Label</key><string>{LABEL}</string>\n\
             <key>ProgramArguments</key><array><string>/bin/sh</string><string>-c</string><string>/usr/bin/curl -K \"{conf}\"</string></array>\n\
             <key>StartInterval</key><integer>{MAC_INTERVAL}</integer>\n\
             <key>RunAtLoad</key><true/>\n\
             </dict></plist>\n\
             PLIST\n\
             launchctl unload ~/Library/LaunchAgents/{LABEL}.plist 2>/dev/null; launchctl load -w ~/Library/LaunchAgents/{LABEL}.plist\n"
        ),
        Os::Termux => format!(
            "mkdir -p ~/.termux/boot && printf '#!/data/data/com.termux/files/usr/bin/sh\\ncrond\\n' > ~/.termux/boot/fleet-pulse.sh && chmod +x ~/.termux/boot/fleet-pulse.sh\n\
             (crontab -l 2>/dev/null | grep -vF 'fleet-pulse/curl.conf'; echo '*/15 * * * * curl -K \"{conf}\"') | crontab -\n\
             crond\n"
        ),
    }
}

/// The identity and the endpoint: each from its flag, then the environment, then the machine-local env file.
fn resolve(o: &mut Opts, home: &Path) -> Result<(), String> {
    let env_file = fs::read_to_string(conf_path(home, "env")).unwrap_or_default();
    let pick = |flag: &str, key: &str| -> String {
        [
            flag.to_string(),
            var(key),
            env_value(&env_file, key).unwrap_or_default(),
        ]
        .into_iter()
        .find(|v| !v.is_empty())
        .unwrap_or_default()
    };
    if o.name.is_empty() {
        let own = pick("", "FLEET_NAME");
        o.name = if own.is_empty() {
            host_key(
                &fleet_store::hosts::host_name(),
                &pick("", "FLEET_NAME_MAP"),
            )
        } else {
            own
        };
    }
    o.group = pick(&o.group, "FLEET_GROUP");
    if o.group.is_empty() {
        o.group = "homelab".into();
    }
    o.gatus = pick(&o.gatus, "GATUS_BASE");
    if o.gatus.is_empty() {
        return Err("no fleet endpoint: pass --gatus URL or set GATUS_BASE".into());
    }
    o.token_file = pick(&o.token_file, "FLEET_TOKEN_FILE");
    kebab("--name", &o.name)?;
    kebab("--group", &o.group)
}

/// The token: stdin for `-`, else the named file, else ~/.config/fleet-pulse/token.
fn read_token(file: &str, home: &Path) -> Result<String, String> {
    if file == "-" {
        let mut s = String::new();
        std::io::stdin()
            .read_to_string(&mut s)
            .map_err(|e| e.to_string())?;
        return Ok(s);
    }
    let p = if file.is_empty() {
        conf_path(home, "token")
    } else {
        PathBuf::from(file)
    };
    fs::read_to_string(&p).map_err(|e| format!("token file {}: {e}", p.display()))
}

/// What the probe's reply means: only a 200 lets the config be written.
fn verdict(key: &str, code: Option<u32>) -> Result<(), String> {
    match code {
        Some(200) => Ok(()),
        Some(404) => Err(format!("{key} is not declared in gatus (HTTP 404): check --group and --name against apps/gatus-fleet/config.yaml; nothing written")),
        Some(c) => Err(format!("{key} check-in got HTTP {c}; nothing written")),
        None => Err(format!("{key} check-in got no reply; nothing written")),
    }
}

/// Refuses to put another machine's config at `target`, this machine's own.
fn own(target: &Path, os: Os, key: &str) -> Result<(), String> {
    if os != detect_os() {
        return Err(format!(
            "--os {} is another machine: pass --out FILE to write its config; nothing written",
            os.name()
        ));
    }
    let was = fs::read_to_string(target).unwrap_or_default();
    if was.is_empty() || was.contains(&format!("/endpoints/{key}/")) {
        return Ok(());
    }
    Err(format!(
        "{} checks this machine in under another key than {key}: pass --out FILE for another machine, or delete it to rename this one; nothing written",
        target.display()
    ))
}

fn enroll(mut o: Opts, curl: &str) -> Result<(), String> {
    let home = PathBuf::from(var("HOME"));
    resolve(&mut o, &home)?;
    let os = if o.os.is_empty() {
        detect_os()
    } else {
        Os::named(&o.os)?
    };
    let lines = paste_lines(os);
    let token = read_token(&o.token_file, &home)?;
    let conf = curl_conf(&o.gatus, &o.group, &o.name, token.trim())?;
    let target = conf_path(&home, "curl.conf");
    let dest = if o.out.is_empty() {
        target.clone()
    } else {
        PathBuf::from(&o.out)
    };

    let key = format!("{}_{}", o.group, o.name);
    if dest == target && !o.probe_only {
        own(&target, os, &key)?;
    }

    // Probe through the very config the timer will run, and keep it only when gatus knows the key.
    let probe = dest.with_extension("probe");
    write_private(&probe, &conf)?;
    let reply = fleet_base::output(Command::new(curl).arg("-K").arg(&probe));
    let _ = fs::remove_file(&probe);
    let reply = reply.map_err(|e| format!("curl: {e}"))?;
    verdict(&key, reply_code(&String::from_utf8_lossy(&reply.stdout)))?;
    println!("fleet-pulse: {key} answered HTTP 200");
    if o.probe_only {
        return Ok(());
    }
    write_private(&dest, &conf)?;
    println!("fleet-pulse: wrote {} (mode 600)", dest.display());
    if dest != target {
        println!(
            "# on the machine: copy {} to {} (mode 600)",
            dest.display(),
            target.display()
        );
    }
    println!("# paste on the machine ({}):\n{lines}", os.name());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::Scratch;

    #[test]
    fn the_env_file_forms_all_read() {
        let t = "# c\n: \"${GATUS_BASE:=https://g.lan}\"\nexport FLEET_GROUP=\"workplace\"\nFLEET_NAME_MAP='a=b c=d'\n: \"${FLEET_NAME_MAP:=x=y}\"\n";
        assert_eq!(env_value(t, "GATUS_BASE").as_deref(), Some("https://g.lan"));
        assert_eq!(env_value(t, "FLEET_GROUP").as_deref(), Some("workplace"));
        assert_eq!(env_value(t, "FLEET_NAME_MAP").as_deref(), Some("a=b c=d"));
        assert_eq!(env_value(t, "NOPE"), None);
    }

    #[test]
    fn a_host_is_its_short_kebab_name_unless_the_map_renames_it() {
        assert_eq!(host_key("Razer_Laptop.lan\n", ""), "razer-laptop");
        assert_eq!(
            host_key("cachyos-x8664-main", "cachyos-x8664-main=linux-cachyos"),
            "linux-cachyos"
        );
        assert_eq!(host_key("hp-victus", "other=thing"), "hp-victus");
    }

    #[test]
    fn the_config_is_one_post_with_the_key_and_the_token() {
        let c = curl_conf("https://g.lan/", "homelab", "gp-mac", "tok").unwrap();
        assert!(c.contains(
            "url = \"https://g.lan/api/v1/endpoints/homelab_gp-mac/external?success=true\""
        ));
        assert!(c.contains("header = \"Authorization: Bearer tok\""));
        assert!(c.contains("request = \"POST\""));
        assert!(curl_conf("https://g.lan", "homelab", "x", "a\"b").is_err());
        assert!(curl_conf("https://g.lan", "homelab", "x", "").is_err());
    }

    #[test]
    fn the_reply_code_is_the_last_http_word() {
        assert_eq!(reply_code("fleet-pulse: homelab_x HTTP 404\n"), Some(404));
        assert_eq!(reply_code(""), None);
    }

    #[test]
    fn each_os_gets_lines_and_a_wrong_one_is_refused() {
        assert!(paste_lines(Os::Linux).contains("enable --now fleet-pulse.timer"));
        assert!(paste_lines(Os::Macos).contains("curl -K \"$HOME/.config/fleet-pulse/curl.conf\""));
        assert!(paste_lines(Os::Termux)
            .contains("*/15 * * * * curl -K \"$HOME/.config/fleet-pulse/curl.conf\""));
        assert!(Os::named("macos").is_ok_and(|o| o == Os::Macos));
        assert!(Os::named("beos").is_err());
    }

    #[test]
    fn the_units_check_in_by_curl_and_wait_on_the_config() {
        assert!(SERVICE.contains("curl -K %h/.config/fleet-pulse/curl.conf"));
        assert!(TIMER.contains("ConditionPathExists=%h/.config/fleet-pulse/curl.conf"));
    }

    #[test]
    fn this_machines_config_is_never_replaced_by_another_machines() {
        let s = Scratch::new("fleet-pulse-own");
        let conf = s.join("curl.conf");
        let here = detect_os();
        let other = if here == Os::Macos {
            Os::Linux
        } else {
            Os::Macos
        };
        assert!(own(&conf, other, "homelab_x")
            .unwrap_err()
            .contains("--out"));
        own(&conf, here, "homelab_x").unwrap();
        fs::write(
            &conf,
            curl_conf("https://g.lan", "homelab", "x", "t").unwrap(),
        )
        .unwrap();
        own(&conf, here, "homelab_x").unwrap();
        assert!(own(&conf, here, "workplace_x")
            .unwrap_err()
            .contains("--out"));
        assert!(own(&conf, here, "homelab_gp-mac")
            .unwrap_err()
            .contains("--out"));
    }

    #[test]
    fn enroll_writes_the_config_only_when_gatus_answers_200() {
        let s = Scratch::new("fleet-pulse-enroll");
        let curl = s.join("bin/curl");
        let stub = |code: u32| {
            agent_core::exec_stub::write_exec(
                &curl,
                &format!("#!/usr/bin/env bash\necho 'fleet-pulse: k HTTP {code}'\n"),
            )
        };
        let tok = s.join("tok");
        fs::write(&tok, "secret\n").unwrap();
        let out = s.join("curl.conf");
        let (tok_s, out_s) = (
            tok.to_string_lossy().into_owned(),
            out.to_string_lossy().into_owned(),
        );
        let mk = || {
            parse(&[
                "--name",
                "gp-mac",
                "--group",
                "workplace",
                "--gatus",
                "https://g.lan",
                "--os",
                "macos",
                "--token-file",
                &tok_s,
                "--out",
                &out_s,
            ])
            .unwrap()
        };
        let curl_s = curl.to_string_lossy().into_owned();
        stub(404);
        assert!(enroll(mk(), &curl_s).unwrap_err().contains("404"));
        assert!(!out.exists());
        stub(200);
        enroll(mk(), &curl_s).unwrap();
        let body = fs::read_to_string(&out).unwrap();
        assert!(body.contains("workplace_gp-mac") && body.contains("Bearer secret"));
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&out).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
}
