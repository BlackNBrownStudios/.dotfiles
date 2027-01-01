//! Day selection through the CLI, with each child's timezone isolated from the test process.

use agent_core::scratch::Scratch;
use chrono::{TimeZone, Timelike};
use std::{fs, process::Command};

struct Log(Scratch);

impl Log {
    fn new(stamps: &[String]) -> Self {
        let root = Scratch::new("ingest-day");
        fs::create_dir_all(root.join("notes")).unwrap();
        fs::create_dir_all(root.join(".local/state/notes")).unwrap();
        fs::write(
            root.join("config.toml"),
            format!(
                "[profile.personal]\nroot = \"{}\"\n",
                root.join("notes").display()
            ),
        )
        .unwrap();
        let lines = stamps
            .iter()
            .map(|ts| format!("{{\"ts\":\"{ts}\",\"action\":\"filed\",\"from\":\"outbox\",\"text\":\"row\"}}\n"))
            .collect::<String>();
        fs::write(root.join(".local/state/notes/ingest.jsonl"), lines).unwrap();
        Self(root)
    }

    fn stamps(&self, zone: &str, args: &[&str]) -> Vec<String> {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_notes"));
        cmd.args(["log", "--json"])
            .args(args)
            .env("HOME", self.0.as_os_str())
            .env("NOTES_CONFIG", self.0.join("config.toml"))
            .env("NOTES_PROFILE", "personal")
            .env("TZ", zone);
        let out = fleet_base::output(&mut cmd).unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout)
            .unwrap()
            .lines()
            .map(|l| {
                serde_json::from_str::<serde_json::Value>(l).unwrap()["ts"]
                    .as_str()
                    .unwrap()
                    .to_owned()
            })
            .collect()
    }
}

#[test]
fn a_next_day_utc_stamp_is_listed_on_the_readers_evening() {
    let stamps = ["2026-12-31T04:00:00Z".into(), "2026-12-30T04:00:00Z".into()];
    let log = Log::new(&stamps);
    assert_eq!(log.stamps("PST8", &["--day", "2026-12-30"]), stamps[..1]);
    assert_eq!(
        log.stamps("PST8", &["--day", "2026-12-31"]),
        Vec::<String>::new()
    );
    assert_eq!(log.stamps("JST-9", &["--day", "2026-12-31"]), stamps[..1]);
}

#[test]
fn the_default_and_days_filters_use_local_midnight_in_both_directions() {
    for (zone, seconds) in [("PST8", -8 * 3600), ("JST-9", 9 * 3600)] {
        let offset = chrono::FixedOffset::east_opt(seconds).unwrap();
        let today = chrono::Utc::now().with_timezone(&offset).date_naive();
        let midnight = offset
            .from_local_datetime(&today.and_hms_opt(0, 0, 0).unwrap())
            .unwrap();
        let local = if seconds < 0 {
            midnight.with_hour(20).unwrap()
        } else {
            midnight.with_hour(1).unwrap()
        };
        let stamps = [
            local.to_utc().to_rfc3339(),
            (midnight - chrono::Duration::minutes(1))
                .to_utc()
                .to_rfc3339(),
        ];
        let log = Log::new(&stamps);
        assert_eq!(log.stamps(zone, &[]), stamps[..1], "{zone}");
        assert_eq!(log.stamps(zone, &["--days", "1"]), stamps[..1], "{zone}");
        assert_eq!(
            log.stamps(zone, &["--days", "2"]),
            [stamps[1].clone(), stamps[0].clone()],
            "{zone}"
        );
        assert!(log.stamps(zone, &["--days", "0"]).is_empty());
    }
}
