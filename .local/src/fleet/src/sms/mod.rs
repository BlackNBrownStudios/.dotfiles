//! `agent-sms`: print the newest SMS verification code sent to an allowlisted agent phone. The flags
//! and exits: `usage.txt`. The phones and their reads: `read.rs`; the code in a text: `code.rs`.

pub mod code;
pub mod read;

use fleet_base::ere::Ere;
use read::{Phone, Poll, Polls, Reach};

const TOOL: &str = "agent-sms";
/// The seconds between reads while --timeout waits. adb offers no push signal for a new SMS, so a
/// bounded poll is the only way to wait for one; AGENT_SMS_POLL_SECS sets it (tests set 0).
const POLL_SECS: f64 = 5.0; // mechanism: the read cadence of a wait, no operator choice
/// The window with no --since: wide by hand, and a minute before the call while --timeout waits for
/// a text, so a code from an earlier request is not returned.
const SINCE_DEFAULT: &str = "10m"; // mechanism: the documented default window
const SINCE_WAIT: &str = "60s"; // mechanism: the documented default window of a wait

/// The flags.
#[derive(Default)]
struct Args {
    since: String,
    matching: String,
    timeout: Option<u64>,
    status: bool,
}

fn die(msg: &str, code: i32) -> i32 {
    eprintln!("{TOOL}: {msg}");
    code
}

/// The flags, or Err the exit code once it is said (0 for --help).
fn args(argv: &[String]) -> Result<Args, i32> {
    let mut a = Args::default();
    let mut timeout = None;
    let mut it = argv.iter();
    while let Some(flag) = it.next() {
        let mut value = || {
            it.next()
                .cloned()
                .ok_or_else(|| die(&format!("{flag} needs a value"), 2))
        };
        match flag.as_str() {
            "--since" => a.since = value()?,
            "--match" => a.matching = value()?,
            "--timeout" => timeout = Some(value()?),
            "--status" => a.status = true,
            "-h" | "--help" => {
                print!("{}", include_str!("usage.txt"));
                return Err(0);
            }
            _ => return Err(die(&format!("unknown argument: {flag} (see --help)"), 2)),
        }
    }
    a.timeout = match timeout {
        None => None,
        Some(t) => Some(
            t.parse()
                .map_err(|_| die("--timeout takes whole seconds", 2))?,
        ),
    };
    Ok(a)
}

/// The allowlisted phones, or Err the usage exit once it is said.
fn allowlist() -> Result<Vec<Phone>, i32> {
    let path = fleet_base::env_set("AGENT_SMS_PHONES")
        .unwrap_or_else(|| format!("{}/.config/agent-sms/phones", fleet_base::var("HOME")));
    let text = std::fs::read_to_string(&path)
        .map_err(|_| die(&format!("no phone allowlist at {path}"), 2))?;
    let phones = read::phones(&text);
    if phones.is_empty() {
        return Err(die(&format!("the allowlist {path} lists no phone"), 2));
    }
    Ok(phones)
}

pub fn run(argv: &[String]) -> i32 {
    match setup(argv) {
        Ok((a, phones, since)) => {
            let reach = Reach::new(&fleet_base::var_or("AGENT_SMS_HOST", "mac-mini"), &phones);
            if a.status {
                status(&phones, &reach)
            } else {
                wait(&a, &phones, &reach, since)
            }
        }
        Err(rc) => rc,
    }
}

/// The flags, the phones and the window's start in epoch ms, each checked before any phone is read.
fn setup(argv: &[String]) -> Result<(Args, Vec<Phone>, i64), i32> {
    let mut a = args(argv)?;
    let phones = allowlist()?;
    if a.since.is_empty() {
        a.since = if a.timeout.is_some() {
            SINCE_WAIT
        } else {
            SINCE_DEFAULT
        }
        .into();
    }
    let since = code::since_ms(&a.since, fleet_base::clock::now())
        .ok_or_else(|| die("--since takes 30s, 2m, 1h or epoch milliseconds", 2))?;
    if !a.matching.is_empty() && !Ere::icase(&a.matching).ok() {
        return Err(die(
            &format!("--match is not a valid extended regex: {}", a.matching),
            2,
        ));
    }
    Ok((a, phones, since))
}

/// Each listed phone: reachable, its SIM state, and whether its SMS inbox reads; 3 when one fails.
fn status(phones: &[Phone], reach: &Reach) -> i32 {
    let probe = "content query --uri content://sms/inbox --projection _id --where '_id<0'";
    let mut rc = 0;
    for Phone { serial, name } in phones {
        let line = match reach.shell(serial, "getprop gsm.sim.state") {
            Err(e) => format!("adb=missing ({e})"),
            Ok(sim) => match reach.shell(serial, probe) {
                Err(e) => format!("adb=ok sim={sim} sms=unreadable ({e})"),
                Ok(o) if read::is_inbox(&o) => format!("adb=ok sim={sim} sms=ok"),
                Ok(o) => format!("adb=ok sim={sim} sms=denied ({})", read::last_line(&o)),
            },
        };
        if !line.ends_with("sms=ok") {
            rc = 3;
        }
        println!("{name} {serial} {line}");
    }
    rc
}

/// Poll until a code or the deadline. A poll a phone did not answer (a USB or adb blip) is retried
/// like an empty one until the deadline, and so is a refusal while another phone reads; at the
/// deadline each listed phone that never read its inbox makes it exit 3, so it is not masked by a
/// phone that answered empty. A refusal fails at once while no phone has read at any poll.
fn wait(a: &Args, phones: &[Phone], reach: &Reach, since: i64) -> i32 {
    let re = Ere::icase(&a.matching);
    let matches = |body: &str| a.matching.is_empty() || re.is_match(body);
    let pause = fleet_base::var("AGENT_SMS_POLL_SECS")
        .parse::<f64>()
        .ok()
        .filter(|s| s.is_finite() && *s >= 0.0)
        .unwrap_or(POLL_SECS);
    let deadline = fleet_base::clock::now() + a.timeout.unwrap_or(0) as i64;
    let mut polls = Polls::default();
    loop {
        match polls.poll(phones, reach, since, &matches) {
            Poll::Code(c) => {
                println!("{c}");
                return 0;
            }
            Poll::Refused => {
                return die(
                    &format!("{} (agent-sms --status)", polls.faults(phones, true)),
                    3,
                )
            }
            Poll::None => {}
        }
        if fleet_base::clock::now() >= deadline {
            let f = polls.faults(phones, false);
            return if f.is_empty() {
                1
            } else {
                die(&format!("{f} (agent-sms --status)"), 3)
            };
        }
        std::thread::sleep(std::time::Duration::from_secs_f64(pause));
    }
}
