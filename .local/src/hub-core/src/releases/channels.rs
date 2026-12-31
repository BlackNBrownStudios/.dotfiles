//! What one app says of its channels: the live version, the worst read status and the channels
//! that never deployed, each read from the channels alone.

use super::{counts, env_rank, rank, said, Release, NOT_READ, UNREAD};
use crate::vocab::Level;

/// Sorts the channels by env, worst first within one, then moves the headline env to the
/// front; returns what is live and how many channels the headline env holds.
pub(super) fn order(channels: &mut [Release]) -> (String, usize) {
    channels.sort_by(|a, b| {
        let key = |r: &Release| (r.unread(), r.level, rank(&r.status));
        (env_rank(&a.channel), key(a), &a.id).cmp(&(env_rank(&b.channel), key(b), &b.id))
    });
    let head = headline(channels);
    let live = live_text(channels, head);
    let lead_env = head
        .or(channels.first())
        .map(|r| r.channel.clone())
        .unwrap_or_default();
    // The headline env leads; the rest keep env order behind it.
    channels.sort_by_key(|r| r.channel != lead_env);
    let lead = channels.iter().filter(|r| r.channel == lead_env).count();
    (live, lead)
}

/// The channel with the newest recorded deploy, among those whose deploy history was read.
pub(super) fn last_deployed(channels: &[Release]) -> Option<&Release> {
    channels
        .iter()
        .filter(|r| r.deploys.error.is_none())
        .filter_map(|r| r.deploys.last.as_ref().map(|d| (d.at, r)))
        .max_by_key(|(at, _)| *at)
        .map(|(_, r)| r)
}

/// The envs behind the headline one, each with its status counts, as one line. The sort keeps
/// an env's channels together, so each run of one env is one entry.
pub(super) fn others_text(rest: &[Release]) -> String {
    rest.chunk_by(|a, b| a.channel == b.channel)
        .map(|env| {
            let words = counts(env.iter().map(|x| x.status.as_str()));
            format!("{} {words}", env[0].channel)
        })
        .collect::<Vec<_>>()
        .join("; ")
}

/// The first channel that was read and has a version: only it speaks for what is live.
fn headline(channels: &[Release]) -> Option<&Release> {
    // Only a channel that was read speaks for what is live: an unread one's pin is not.
    let value = Release::version;
    channels.iter().find(|r| !r.unread() && value(r).is_some())
}

/// What is live: every distinct version read in the headline env, so a web and an api that
/// differ both show.
fn live_text(channels: &[Release], head: Option<&Release>) -> String {
    let value = Release::version;
    head.map_or_else(
        || {
            (if channels.iter().all(Release::unread) {
                NOT_READ
            } else {
                "not recorded"
            })
            .into()
        },
        |h| {
            let mut vs: Vec<String> = vec![];
            for v in channels
                .iter()
                .filter(|r| r.channel == h.channel && !r.unread())
                .filter_map(value)
            {
                if !vs.contains(&v) {
                    vs.push(v);
                }
            }
            let vs = said(&vs);
            if h.implicit {
                vs
            } else {
                format!("{vs} {}", h.channel)
            }
        },
    )
}

/// The app's status (its worst read channel's) and level, from its read channels.
pub(super) fn status_of(read: &[&Release], channels: &[Release]) -> (String, Level) {
    let status = read
        .iter()
        .map(|r| r.status.as_str())
        .min_by_key(|s| rank(s))
        .unwrap_or(UNREAD)
        .to_string();
    // A tripped watch or failed deploy on an unread channel still says; nothing read is at
    // least amber.
    let says = channels
        .iter()
        .map(Release::says_for_app)
        .min()
        .unwrap_or_default();
    let level = if read.is_empty() {
        says.min(Level::Warn)
    } else {
        says
    };
    (status, level)
}

/// ` (3 none declared)` for the channels that never deployed, else empty.
pub(super) fn undeployed_text(channels: &[Release]) -> String {
    let undeployed = counts(
        channels
            .iter()
            .filter(|r| !r.implicit && r.deploys.last.is_none())
            .map(|r| {
                if r.deploys.error.is_some() {
                    NOT_READ
                } else {
                    r.no_deploy()
                }
            }),
    );
    if undeployed.is_empty() {
        String::new()
    } else {
        format!(" ({undeployed})")
    }
}
