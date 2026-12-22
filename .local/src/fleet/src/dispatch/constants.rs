//! Fixed dispatch policy shared by native readers and the remaining shell readers.
//! constants [--name NAME]    all constants as NAME TAB VALUE, or one value; unknown names refuse

use super::op::Ops;
use crate::call::emit;

macro_rules! constants {
    ($($name:ident: $ty:ty = $value:expr;)+) => {
        $(pub const $name: $ty = $value;)+

        fn values() -> Vec<(&'static str, String)> {
            vec![$((stringify!($name), $name.to_string())),+]
        }
    };
}

constants! {
    DISPATCH_CANARY_KEEP: i64 = 5;
    DISPATCH_ORPHAN_HOURS: i64 = 72;
    DISPATCH_ORPHAN_ROW_HOURS: i64 = 24;
    DISPATCH_SKIP_TTL_HOURS: i64 = 12;
    DISPATCH_TRAINEE_REVIEW_HOURS: i64 = 6;
    DISPATCH_ROLLUP_DAYS: i64 = 7;
    DISPATCH_ROLLUP_MIN: i64 = 3;
    DISPATCH_ROLLUP_BOARD: &str = "agent-runtime";
    DISPATCH_ROLLUP_TAGS: &str = "#size/s #of/ar-4724 #low";
    DISPATCH_PROVIDER_HOLD_MIN: i64 = 60;
    DISPATCH_STARVED_MIN: i64 = 60;
    DISPATCH_FLAP_MOVES: i64 = 3;
    DISPATCH_REGATE_HOURS: i64 = 12;
    DISPATCH_TWIN_DAYS: i64 = 14;
    DISPATCH_TWIN_MIN: i64 = 20;
    DISPATCH_TWIN_TOP: i64 = 5;
    DISPATCH_TWIN_CHARS: i64 = 200;
    DISPATCH_DETAIL_CHARS: usize = 800;
    DISPATCH_EXIT_MAX: i64 = 40;
    DISPATCH_START_WAIT: i64 = 120;
    DISPATCH_REAP_GRACE: i64 = 600;
    DISPATCH_REAP_CONFIRM: i64 = 120;
    DISPATCH_HOST_DEAD: i64 = 1800;
    DISPATCH_ASK_FRESH_H: i64 = 24;
    DISPATCH_PREEMPT_REST: i64 = 60;
    DISPATCH_LANE_FLOOR: &str = "sonnet";
}

fn output(name: Option<&str>) -> Result<String, String> {
    let values = values();
    match name {
        Some(name) => values
            .into_iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| value)
            .ok_or_else(|| format!("constants: unknown name {name}")),
        None => Ok(values
            .into_iter()
            .map(|(key, value)| format!("{key}\t{value}"))
            .collect::<Vec<_>>()
            .join("\n")),
    }
}

pub(super) const OPS: &Ops = &[("constants", &["--name"], 0, |c| {
    emit(output(c.flag("--name"))?);
    Ok(0)
})];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_export_preserves_string_values_and_refuses_unknown_names() {
        let all = output(None).unwrap();
        assert!(all.lines().all(|line| line.split_once('\t').is_some()));
        assert!(all.contains(&format!("DISPATCH_ROLLUP_TAGS\t{DISPATCH_ROLLUP_TAGS}")));
        assert_eq!(
            output(Some("DISPATCH_ROLLUP_TAGS")).unwrap(),
            DISPATCH_ROLLUP_TAGS
        );
        assert!(output(Some("DISPATCH_PREEMPT")).is_err());
    }
}
