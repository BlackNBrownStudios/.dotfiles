//! agentctl-deploy-step: run one After deploy: or after-merge step agent-land filed as a job item, with no
//! session. There is no bash tool behind it, so `--version` says `bash none`. Its code: [`fleet::deploy_step`].

fn main() {
    fleet::front::main_native("agentctl-deploy-step", fleet::deploy_step::main)
}
