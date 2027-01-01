//! The launches a round begins while it still picks (ar-12890): kickround.rs's picks_loop calls launch_early for
//! each pick it places, and kicklaunch.rs's first wave takes over what is running.

use super::kicklaunch::{fail_run, replay, round_dir, start_item_launch, wave_size};
use super::kickround::place_input;
use super::restorepull::walk_env;
use super::switch::Pass;

/// ar-12890: begin the launch of round pick <i> as soon as it is placed, so the round's first start no longer
/// waits for the picks behind it (the pick phase, p90 23 s). Only a local pick: a worker pick waits on the
/// round's store push (push_wait), which carries all of them. No more than the first wave would take (wave_size),
/// so the fail-run limit holds; the gate and kick_yields are still read before each later pick (pick_ready), and
/// a launch begun here is finished with the wave's (waves). The launch's output goes to the round's scratch dir.
pub(super) fn launch_early(pass: &mut Pass, i: usize) -> Result<(), String> {
    if !pass.round.picks[i].host.is_empty() {
        return Ok(());
    }
    // A step edge for a TERM, as launch_wave has.
    fleet_base::signals::stop_if_caught();
    // Untrusted until a start has worked this pass: a worker pick placed later may sit on a host whose last
    // launch failed, which launch_trusted reads once the whole round is placed.
    let untrusted = pass.run.started == 0;
    if pass.round.early.len() >= wave_size(usize::MAX, untrusted, pass.round.fails, fail_run()) {
        return Ok(());
    }
    if pass.round.early_dir.is_none() {
        pass.round.early_dir = round_dir(pass, "round").ok();
    }
    let Some(dir) = pass.round.early_dir.clone() else {
        return Ok(()); // no scratch dir: the wave launches it
    };
    let (table, env) = place_input(pass);
    let input = dir.join(format!("place-{i}"));
    std::fs::write(&input, table)
        .map_err(|e| format!("start: cannot write the round's table: {e}"))?;
    let today = walk_env(pass)?;
    let launch = start_item_launch(pass, i, &dir, &input, &env, &today);
    pass.round.early.push(launch);
    Ok(())
}

/// A pick phase that ended in an error leaves its early launches running with no wave to finish them, and the
/// error ends the pass: wait them out, say what each one said, and drop the round's scratch dir, so no child is
/// left unreaped and no start is silent. Each `store start` records its own item.
pub(super) fn abandon_early(pass: &mut Pass) {
    let Some(dir) = pass.round.early_dir.take() else {
        return; // no scratch dir, so nothing was launched early
    };
    for mut l in pass.round.early.drain(..) {
        l.reap();
        replay(&dir, l.i);
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[cfg(test)]
mod tests {
    use super::super::kickround::RoundPick;
    use super::*;

    #[test]
    fn an_early_launch_is_a_local_picks_and_no_more_than_an_untrusted_wave() {
        let mut pass = Pass {
            dry: true, // a launch with no child: what is launched, not the start itself
            ..Pass::default()
        };
        let hosts = ["w1", "", "", "", "", ""];
        pass.round.picks = hosts
            .iter()
            .map(|h| RoundPick {
                slug: "a".into(),
                host: (*h).into(),
                it: r#"{"slug":"a","project":"p"}"#.into(),
                ..RoundPick::default()
            })
            .collect();
        // NEGATIVE CONTROL: a worker pick waits for the wave, which waits on the store push
        launch_early(&mut pass, 0).unwrap();
        assert!(pass.round.early.is_empty() && pass.round.early_dir.is_none());
        for i in 1..hosts.len() {
            launch_early(&mut pass, i).unwrap();
        }
        let begun: Vec<usize> = pass.round.early.iter().map(|l| l.i).collect();
        let cap = wave_size(hosts.len(), true, 0, fail_run());
        assert_eq!(begun, (1..=cap).collect::<Vec<_>>());
        // a pick phase that ends in an error leaves no launch and no scratch dir behind
        let dir = pass.round.early_dir.clone().unwrap();
        assert!(dir.is_dir());
        abandon_early(&mut pass);
        assert!(pass.round.early.is_empty() && !dir.exists());
    }
}
