//! A rail entry's tone and state word, worked out once here and sent on every node and link,
//! so a drawer that reads the JSON (agent-web `flow.js`) never works them out again.

use super::{Link, LinkState, Node, Pick};
use crate::view::Tone;
use serde::Serialize;

impl Pick<'_> {
    /// Its tone: red for a stopped state or a link a hold stops (a deliberate hold, `calm`, is
    /// plain), amber for one past its bound or a link a gate paused.
    pub fn tone(&self) -> Tone {
        match self {
            Pick::Node(n) if n.stopped => Tone::Bad,
            Pick::Node(n) if n.hot => Tone::Warn,
            Pick::Link(l) if l.state == LinkState::Held && !l.calm => Tone::Bad,
            Pick::Link(l) if l.hot || l.state == LinkState::Paused => Tone::Warn,
            _ => Tone::Plain,
        }
    }

    /// Its state word: a link's own, a state's stopped, past bound, held on purpose or ok.
    pub fn word(&self) -> &'static str {
        match self {
            Pick::Link(l) if l.state == LinkState::On && l.hot => "past bound",
            Pick::Link(l) => l.state.as_str(),
            Pick::Node(n) if n.stopped => "stopped",
            Pick::Node(n) if n.hot => "past bound",
            Pick::Node(n) if n.calm => "held",
            Pick::Node(_) => "ok",
        }
    }
}

/// A rail entry as it is sent: its own fields with its tone and state word, so a drawer that
/// reads the JSON (agent-web `flow.js`) never works them out again.
#[derive(Serialize)]
struct Marked<'a, T: Serialize> {
    #[serde(flatten)]
    entry: &'a T,
    tone: Tone,
    word: &'static str,
}

fn marked<'a, T: Serialize, S: serde::Serializer>(
    v: &'a [T],
    pick: fn(&'a T) -> Pick<'a>,
    s: S,
) -> Result<S::Ok, S::Error> {
    s.collect_seq(v.iter().map(|entry| {
        let p = pick(entry);
        Marked {
            entry,
            tone: p.tone(),
            word: p.word(),
        }
    }))
}

pub(super) fn nodes<S: serde::Serializer>(v: &[Node], s: S) -> Result<S::Ok, S::Error> {
    marked(v, Pick::Node, s)
}

pub(super) fn links<S: serde::Serializer>(v: &[Link], s: S) -> Result<S::Ok, S::Error> {
    marked(v, Pick::Link, s)
}
