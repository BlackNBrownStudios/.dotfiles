use super::*;

pub(super) fn artifact_rows(
    art: &Path,
    run: &PickRun,
    bundle: bool,
    globs: &[&str],
    rows: &mut Vec<Row>,
    left: &mut Left,
) -> Result<(), String> {
    let name = art
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_string();
    let tier = junit::tier_of(&name, globs);
    let meta_path = art.join("meta.json");
    let at = Row {
        tier: tier.clone(),
        ..base(run)
    };
    if meta_path.is_file() {
        match from_meta(art, &meta_path, &at, left) {
            Ok(r) => rows.extend(r),
            Err(e) => return Err(format!("{name}: {e}")),
        }
        return Ok(());
    }
    let mut files = vec![];
    junit::reports(art, 3, &mut files);
    if files.is_empty() {
        return Ok(());
    }
    let nunit = files
        .iter()
        .any(|f| f.file_name().is_some_and(|n| n == "results.xml"));
    if nunit && !bundle {
        return Err(format!(
            "{name}: Unity results with no meta.json, so no tested commit to key them on"
        ));
    }
    report_rows(files, nunit, &tier, &at, rows, left);
    Ok(())
}

fn report_rows(
    files: Vec<PathBuf>,
    nunit: bool,
    tier: &str,
    at: &Row,
    rows: &mut Vec<Row>,
    left: &mut Left,
) {
    for f in files {
        let dirname = f
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_string();
        let tier = match dirname.rsplit('-').next() {
            Some("PlayMode") if nunit => "playmode".to_string(),
            Some("EditMode") if nunit => "editmode".to_string(),
            _ => tier.to_string(),
        };
        let at = Row {
            tier,
            dir: dirname,
            source: if nunit { "bundle" } else { "report" }.into(),
            ..at.clone()
        };
        match std::fs::read_to_string(&f)
            .map_err(|e| e.to_string())
            .and_then(|x| rows_of(&x, &at.tier, &at))
        {
            Ok((mut r, l)) => {
                left.cases += l;
                if nunit {
                    let role = bundle_role(&r);
                    r.iter_mut().for_each(|x| x.role = role.into());
                }
                rows.extend(r);
            }
            Err(_) => left.files += 1,
        }
    }
}
