//! The Flow tab's action menu, inbox fold and link panels: their reads and the writes the menu takes.

use super::*;

impl App {
    /// The folds under Flow's table: the candidates, and the inbox while its fold is open.
    pub fn read_folds(&mut self) {
        self.read_candidates();
        self.read_inbox();
        self.read_gates();
    }

    /// The rail picked intake or dispatch: an open panel with no read reads now.
    pub(super) fn gates_opened(&mut self) {
        if self.qv.wants_gates() {
            self.read_gates();
        }
    }

    /// A link panel's read came back; read again if asked meanwhile. A read of a panel since shut
    /// or changed is dropped.
    pub(super) fn got_gates(&mut self, link: &'static str, g: crate::flowgates::Gates) {
        if self.qv.gates_open == Some(link) {
            self.qv.gates = Some(g);
        }
        if self.qv.gates_read.done() {
            self.read_gates();
        }
    }

    /// The open link panel's read (`flowgates::read`), in a worker: when it opens, on entering
    /// the Flow tab and on `r` there. A shut panel reads nothing.
    fn read_gates(&mut self) {
        let Some(link) = self.qv.gates_open else {
            return;
        };
        if self.qv.gates_read.want() {
            let tx = self.tx.clone();
            let runner = self.runner.clone();
            std::thread::spawn(move || {
                let g = crate::flowgates::read(runner.as_ref(), link, jobs::now());
                let _ = tx.send(Msg::Gates(link, Box::new(g)));
            });
        }
    }

    /// The rail's inbox or `I` opened the fold: an open fold with no read reads now.
    pub(super) fn inbox_opened(&mut self) {
        if self.qv.wants_inbox() {
            self.read_inbox();
        }
    }

    /// An inbox read came back: keep the selection on its item, and read again if asked meanwhile.
    pub(super) fn got_inbox(&mut self, r: hub_core::intake_review::Review) {
        self.qv.read_inbox(r);
        if let Some(q) = &self.queue {
            let now = jobs::now();
            let was = self.qv.selected(q, now).map(|i| i.slug.clone());
            self.qv.reselect(was, q, cands_of(&self.candidates), now);
        }
        if self.qv.inbox_read.done() {
            self.read_inbox();
        }
    }

    /// The open Inbox fold's read (`hub_core::intake_review`), in a worker: when it opens, on
    /// entering the Flow tab and on `r` there, and after a Flow action. A shut fold reads nothing.
    fn read_inbox(&mut self) {
        if self.qv.inbox_open && self.qv.inbox_read.want() {
            let tx = self.tx.clone();
            let runner = self.runner.clone();
            std::thread::spawn(move || {
                let r = hub_core::intake_review::read(runner.as_ref());
                let _ = tx.send(Msg::Inbox(Box::new(r)));
            });
        }
    }

    /// Run what the Flow tab's action menu took, through the write its agent-web button makes:
    /// an action-table row (a session row on the live session holding the item, found now), a
    /// board write, or a project switch. Each is audited as the web audits it.
    pub(super) fn run_menu(&mut self, label: String, run: crate::actmenu::Run) {
        use crate::actmenu::Run;
        let gather = self.seams.gather;
        match run {
            Run::Table { name, args } => {
                let def = action_table::find(name);
                let target = args.get("target").cloned().unwrap_or_default();
                let action = def
                    .as_ref()
                    .map_or_else(|| "action.refused".into(), action_table::audit_action);
                let e = entry(&action, &target).to(serde_json::json!(args));
                self.queue_act(label, e, move |r| {
                    let def = def.ok_or_else(|| format!("no action {name}"))?;
                    let mut args = args;
                    if def.on == action_table::Record::Session {
                        let at = crate::queuetab::acts::session_of(&gather(r), &target)?;
                        args.insert("target".into(), at);
                    }
                    let ctx = action_table::Ctx {
                        gather,
                        ..action_table::Ctx::new(r)
                    };
                    action_table::run(&def, &args, true, &ctx).map_err(String::from)
                });
            }
            Run::Board(w) => {
                let e = w.audit_entry(&hub_core::audit::local_actor(), "hub");
                self.queue_act(label, e, move |r| hub_core::tasks::apply(r, &w));
            }
            Run::Switch {
                profile,
                project,
                field,
                value,
            } => {
                let e = entry("settings.project-set", &project)
                    .to(serde_json::json!({ "profile": profile, "field": field, "value": value }));
                self.queue_act(label, e, move |r| {
                    hub_core::projects::set_switch(r, &profile, &project, field, value)
                });
            }
        }
    }
}
