//! Shared fixtures for tests of terminals started from another terminal:
//! the neutral parent/worker tree, a small builder for scripted variants,
//! and the herdr-app document/view shapes the structure tests read.

use crate::sidebar::fixture::{agent, term, view};
use hc_proto::machine::MachineView;
use hc_proto::terminal::Terminal;
use hc_proto::watch::{Document, View};
use serde_json::{Value, json};
use std::sync::Arc;

pub(crate) fn orphan(address: &str, created_ms: u64) -> Terminal {
    let mut orphan = agent(address, "working");
    orphan.argv = vec!["claude".into()];
    orphan.created_ms = created_ms;
    orphan
}

/// A worker of `parent`, in creation order `created_ms`, reporting `word`
/// as program `app`, or with no reporter when `word` is `None`.
#[rustfmt::skip]
pub(crate) fn worker((address, name): (&str, &str), parent: &str, word: Option<&str>, app: &str, created_ms: u64,
) -> Terminal {
    let mut worker = match word {
        Some(word) => agent(address, word), None => term(address), };
    if let Some(status) = worker.status.as_mut() {
        status.app = app.into();
    }
    worker.name = Some(name.into());
    worker.parent = Some(parent.into());
    worker.created_ms = created_ms;
    worker
}

/// A plain terminal started from `parent`, with no reporter or placement.
#[rustfmt::skip]
pub(crate) fn plain_worker(address: &str, parent: &str, name: &str, created_ms: u64) -> Terminal {
    worker((address, name), parent, None, "", created_ms)
}

/// A consuming builder for a scripted parent/worker inventory.
#[rustfmt::skip]
#[derive(Default)]
pub(crate) struct WorkerTree {
    terms: Vec<Terminal>, }

impl WorkerTree {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn push(mut self, terminal: Terminal) -> Self {
        self.terms.push(terminal);
        self
    }

    /// A plain terminal with no placement labels.
    pub(crate) fn terminal(self, address: &str, created_ms: u64) -> Self {
        let mut terminal = term(address);
        terminal.created_ms = created_ms;
        self.push(terminal)
    }

    /// A non-reporter worker of `parent`.
    pub(crate) fn plain_worker(
        self,
        address: &str,
        parent: &str,
        name: &str,
        created_ms: u64,
    ) -> Self {
        self.push(plain_worker(address, parent, name, created_ms))
    }

    pub(crate) fn terminals(self) -> Vec<Terminal> {
        self.terms
    }
}

/// `plan` (`t1`, working, in space `acme-shop`) with `task-1` (`t2`,
/// working) holding `task-1a` (`t3`, blocked), then `task-2` (`t4`, done)
/// and `helper` (`t5`, no reporter), in creation order.
#[rustfmt::skip]
pub(crate) fn plan_terminals() -> Vec<Terminal> {
    let mut plan = agent("t1", "working");
    plan.status.as_mut().expect("reporter").app = "claude".into();
    plan.name = Some("plan".into());
    plan.labels.insert("herdr.space".into(), "acme-shop".into());
    vec![plan, worker(("t2", "task-1"), "t1", Some("working"), "codex", 1),
        worker(("t3", "task-1a"), "t2", Some("blocked"), "codex", 2),
        worker(("t4", "task-2"), "t1", Some("done"), "codex", 3), worker(("t5", "helper"), "t1", None, "", 4),]
}

/// `terminal` with a completion of `turn` nobody has seen.
#[rustfmt::skip]
pub(crate) fn unseen(mut terminal: Terminal, turn: u64) -> Terminal {
    terminal.turn = turn;
    terminal.labels.insert("herdr.seen".into(), "0".into());
    terminal
}

/// An app document with space `S`, one tab per `(tab id, terminal)`.
#[rustfmt::skip]
pub(crate) fn app_doc(tabs: &[(&str, &str)]) -> Value {
    let tabs = tabs.iter().map(|(tab, terminal)| {
            json!({"id": tab, "root": {"type": "block", "content": {"terminal": terminal}}})
        }).collect::<Vec<_>>();
    json!({"spaces": [{"id": "S", "name": "S", "folder": "/home/user/proj", "tabs": tabs}]})
}

/// A scripted view whose local herdr-app document is `app_doc(tabs)`.
#[rustfmt::skip]
pub(crate) fn view_with_app_doc(terminals: Vec<Terminal>, machines: Vec<MachineView>, tabs: &[(&str, &str)]) -> View {
    let mut view = view(terminals, machines);
    view.documents_mut().insert(hc_proto::watch::DocKey { machine: None, name: "herdr-app".into(), },
        Arc::new(Document { value: app_doc(tabs), version: 1,..Default::default() }));
    view
}
