//! Batch mode evaluation for chain links and the bounded models stream.
use super::{flags_only, need, print, stdin_value, whole, Fail};
use crate::{call::Call, json::Value, runtypes::RunTypes};

pub(super) fn op(c: &Call) -> Result<bool, Fail> {
    match c.op.as_str() {
        "mode-annotate" => {
            flags_only(c, &["--run-types", "--mode"])?;
            let rt = RunTypes::load(need(c, "--run-types")?).map_err(Fail::Read)?;
            let code = rt.annotate(need(c, "--mode")?).map_err(Fail::Read)?;
            if code != 0 {
                return Err(Fail::Read(format!("mode-annotate: jq exited {code}")));
            }
        }
        "canary-indices" => {
            flags_only(c, &["--run-types", "--now", "--days"])?;
            let rt = RunTypes::load(need(c, "--run-types")?).map_err(Fail::Read)?;
            let items = stdin_value()?;
            let floor = whole::<i64>(c, "--now")? - whole::<i64>(c, "--days")? * 86400;
            print(
                &(canary_indices(&rt, &items, floor)
                    .map_err(Fail::Read)?
                    .to_json()
                    + "\n"),
            )?;
        }
        _ => return Ok(false),
    }
    Ok(true)
}

fn canary_indices(rt: &RunTypes, items: &Value, floor: i64) -> Result<Value, String> {
    let candidates: Vec<_> = items
        .items()
        .iter()
        .enumerate()
        .filter(|(_, it)| {
            crate::clock::from_utc_iso(&it.at("finished").text()).unwrap_or(0) > floor
                && it.at("status").as_str() == Some("failed")
                && it
                    .or("end_reason", &Value::Str(String::new()))
                    .text()
                    .is_empty()
        })
        .collect();
    let input = Value::Arr(candidates.iter().map(|(_, it)| (*it).clone()).collect());
    Ok(Value::Arr(
        rt.mode_indices("canary", &input)?
            .items()
            .iter()
            .filter_map(|i| {
                candidates
                    .get(i.as_f64().unwrap_or(0.0) as usize)
                    .map(|(index, _)| Value::Num(*index as f64))
            })
            .collect(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chain_matches_only_failed_unexplained_closes_inside_the_window() {
        let rt = RunTypes::parse(
            "types",
            r#"{"run_types":{"canary":{"kind":"mode","item_match":".custom == true"}}}"#,
        )
        .unwrap();
        let items = crate::json::parse(r#"[
            {"status":"failed","finished":"2026-01-02T00:00:00Z","custom":true},
            {"status":"failed","finished":"2026-01-02T00:00:00Z","custom":false},
            {"status":"ok","finished":"2026-01-02T00:00:00Z","custom":true},
            {"status":"failed","finished":"2026-01-02T00:00:00Z","custom":true,"end_reason":"limit"},
            {"status":"failed","finished":"2026-01-01T00:00:00Z","custom":true},
            {"status":"failed","finished":"2026-01-02T00:00:00.500Z","custom":true}
        ]"#).unwrap();
        let floor = crate::clock::jq_epoch("2026-01-01T00:00:00Z").unwrap();
        assert_eq!(canary_indices(&rt, &items, floor).unwrap().to_json(), "[0]");
        assert_eq!(
            canary_indices(&rt, &items, floor + 86400)
                .unwrap()
                .to_json(),
            "[]"
        );
    }
}
