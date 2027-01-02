//! The Flow tab's action menu, inbox fold and link panels: their reads and the writes the menu takes.

use super::*;

impl App {
    /// The folds under Flow's table: the candidates, the inbox while its fold is open, and the
    /// factory definitions.
    pub fn read_folds(&mut self) {
        self.read_candidates();
        self.read_inbox();
        self.read_gates();
        self.read_factory();
    }

    /// The factory definitions (`hub_core::factory::definitions`), in a worker: on entering the Flow tab
    /// and on `r` there, as the other folds.
    fn read_factory(&mut self) {
        if self.qv.factory_read.want() {
            let tx = self.tx.clone();
            std::thread::spawn(move || {
                let _ = tx.send(Msg::Factory(Box::new(hub_core::factory::definitions())));
            });
        }
    }

    /// A factory read came back; read again if asked meanwhile.
    pub(super) fn got_factory(&mut self, f: hub_core::factory::Factories) {
        self.qv.factory = Some(f);
        if self.qv.factory_read.done() {
            self.read_factory();
        }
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
            let now = self.now();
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

    pub(super) fn project_menu_key(&mut self, k: KeyEvent) -> bool {
        if let Some(menu) = self.pv.menu.as_mut() {
            match menu.key(k.code) {
                crate::actmenu::Took::Close => self.pv.menu = None,
                crate::actmenu::Took::Run(label, crate::actmenu::Run::Table { name, args }) => {
                    self.pv.menu = None;
                    self.project_act(label, name, args);
                }
                _ => {}
            }
            return true;
        }
        false
    }

    pub(super) fn project_write_key(
        &mut self,
        k: KeyEvent,
        cards: &[hub_core::projects::Card],
    ) -> bool {
        if let (KeyCode::Char(key @ ('P' | 'I')), true) = (k.code, self.list_keys_free()) {
            if let Some(c) = self.pv.selected(cards) {
                let (profile, name) = (c.profile.clone(), c.project.clone());
                if key == 'P' {
                    self.prio_act(profile, name, hub_core::projects::next_prio(&c.prio));
                } else {
                    self.intake_act(profile, name, hub_core::projects::next_intake(&c.intake));
                }
            }
            return true;
        }
        false
    }

    pub(super) fn queue_bump(&mut self, slug: String, prio: &'static str) {
        self.run_menu(
            format!("bump {slug} to {prio}"),
            crate::actmenu::Run::Table {
                name: "item-bump",
                args: action_table::Args::from([
                    ("target".into(), slug),
                    ("priority".into(), prio.into()),
                ]),
            },
        );
    }

    /// Run the menu's row with the shared audit writer. Session actions resolve the live
    /// session holding the item when the worker runs.
    pub(super) fn run_menu(&mut self, label: String, run: crate::actmenu::Run) {
        use crate::actmenu::Run;
        let gather = self.seams.gather;
        let (name, mut args) = match run {
            Run::Table { name, args } => (name, args),
            Run::Board(w) => ("board-write", w.action_args()),
        };
        self.queue_act(label, move |r| {
            if action_table::find(name).is_some_and(|d| d.on == action_table::Record::Session) {
                let target = args.get("target").cloned().unwrap_or_default();
                let at = crate::queuetab::acts::session_of(&gather(r), &target)?;
                args.insert("target".into(), at);
            }
            run_table(r, gather, name, &args)
        });
    }
}
