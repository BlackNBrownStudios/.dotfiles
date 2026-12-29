//! The scripted Forgejo network the land tests read through: curl replies in order, each call's args kept.

use agent_core::forge::api::{Client, Net, Reply};
use std::collections::VecDeque;
use std::time::Duration;

/// curl replies in order; the args of each call.
pub struct Net1(pub VecDeque<Reply>, pub Vec<Vec<String>>);

impl Net for Net1 {
    fn curl(&mut self, args: &[String], _stdin: &[u8]) -> Reply {
        self.1.push(args.to_vec());
        self.0.pop_front().expect("an unexpected curl call")
    }
    fn sleep(&mut self, _d: Duration) {}
}

pub fn reply(rc: i32, body: &str, err: &str) -> Reply {
    Reply {
        rc,
        body: body.as_bytes().to_vec(),
        err: err.as_bytes().to_vec(),
    }
}

/// A client on the scripted network, with a token, that never waits on a proxy.
pub fn client(replies: Vec<Reply>) -> Client<Net1> {
    Client {
        net: Net1(replies.into(), vec![]),
        token: "tok".into(),
        gate_wait: Duration::ZERO,
        gate_tries: 1,
    }
}
