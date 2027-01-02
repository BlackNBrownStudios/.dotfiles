//! agent-web-record: point the agent-web Ingress at this machine
//! ([`fleet::agent_web_record::cli`]).

fn main() {
    fleet::front::main_native("agent-web-record", fleet::agent_web_record::cli)
}
