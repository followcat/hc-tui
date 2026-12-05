// Derived from herdr-app src/window.rs (`track_folders`) (Apache-2.0).
//! The workspace branch probe on cores without `repository_facts`: the
//! worker, the cadence tick and the sidebar overlay. The worker connects
//! lazily like the Waiting worker (no eligible terminal, no connection)
//! and runs one `machine.exec` of the read-only `git rev-parse` per
//! machine and folder, however many terminals are there. A machine whose
//! exec is refused or not offered is not asked again on that connection.
//! Every failure leaves the branch blank, with no notice and nothing
//! logged. The rules live in `crate::workspace_branch`; docs/sidebar.md
//! describes the behaviour.

use super::branch_probe_wire::{Ran, rev_parse};
use super::*;
use crate::chrome::snapshot::ClientShellPane;
use crate::workspace_branch::{self, Answer, Check};
use hc_proto::client::Client;
use hc_proto::watch::{Link, OpenRpc};
use std::collections::{BTreeSet, HashMap};
use std::time::{Duration, Instant};

/// How soon a tick retries after a full request channel.
const RETRY: Duration = Duration::from_secs(1);

/// One folder on one machine; its answer serves every terminal there.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Ask {
    /// `machine.exec`'s `on`; `None` is the connected core's machine.
    pub machine: Option<String>,
    pub cwd: String,
}

/// A folder's answer, routed back to the terminals still there.
#[derive(Debug, Clone)]
pub(super) struct Reply {
    pub ask: Ask,
    pub answer: Answer,
}

/// The probe's live state on the app.
pub(super) struct BranchProbe {
    /// The last ask per terminal address: the cadence's memory.
    pub(super) checks: HashMap<String, Check>,
    /// The last answer per terminal address (`None`: blank).
    pub(super) answers: HashMap<String, Option<String>>,
    tx: mpsc::Sender<Vec<Ask>>,
    /// Holds the request end until `set_operations` starts the worker.
    req_rx: Option<mpsc::Receiver<Vec<Ask>>>,
    res_tx: mpsc::Sender<Reply>,
    pub(super) rx: mpsc::Receiver<Reply>,
    /// Aborted on drop, like the Waiting worker.
    task: Option<tokio::task::JoinHandle<()>>,
    /// The armed fallback deadline (`wake_deadline` picks it up).
    pub(super) due: Option<Instant>,
}

impl BranchProbe {
    pub(super) fn new() -> Self {
        let (tx, req_rx) = mpsc::channel(8);
        let (res_tx, rx) = mpsc::channel(64);
        BranchProbe {
            checks: HashMap::new(),
            answers: HashMap::new(),
            tx,
            req_rx: Some(req_rx),
            res_tx,
            rx,
            task: None,
            due: None,
        }
    }

    /// Starts the worker on `open`, once.
    pub(super) fn start(&mut self, open: OpenRpc) {
        if let Some(requests) = self.req_rx.take() {
            self.stop();
            self.task = Some(spawn_worker(open, requests, self.res_tx.clone()));
        }
    }

    pub(super) fn stop(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

/// The worker: queued asks merge (never dropped), the first opens the
/// shared opener, one cached client afterwards, reopened on death with a
/// fresh refusal memory.
fn spawn_worker(
    open: OpenRpc,
    mut requests: mpsc::Receiver<Vec<Ask>>,
    results: mpsc::Sender<Reply>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut client: Option<Client> = None;
        let mut refused: BTreeSet<Option<String>> = BTreeSet::new();
        while let Some(mut asks) = requests.recv().await {
            while let Ok(more) = requests.try_recv() {
                asks.extend(more);
            }
            asks.sort();
            asks.dedup();
            if client.as_ref().is_none_or(Client::is_closed) {
                refused.clear();
                client = open().await.ok();
            }
            for ask in asks {
                let answer = match client.as_ref() {
                    None => Answer::UNKNOWN,
                    Some(_) if refused.contains(&ask.machine) => Answer::NONE,
                    Some(conn) => match rev_parse(conn, &ask.machine, &ask.cwd).await {
                        Ran::Answered(answer) => answer,
                        Ran::Refused => {
                            refused.insert(ask.machine.clone());
                            Answer::NONE
                        }
                        Ran::Failed => Answer::UNKNOWN,
                    },
                };
                if results.send(Reply { ask, answer }).await.is_err() {
                    return;
                }
            }
        }
    })
}

impl App {
    /// Drop what left, queue the folders whose answer could have changed
    /// and arm the fallback. Runs on every publish and on the armed
    /// deadline, never per frame.
    pub(super) fn tick_branch(&mut self, now: Instant) {
        let enabled = workspace_branch::enabled(&self.view.features);
        // Each eligible terminal's folder, busy edge and turn now.
        let live: HashMap<String, (String, bool, u64)> = if enabled {
            self.view
                .inventory
                .terminals()
                .values()
                .filter(|term| workspace_branch::eligible(term))
                .filter_map(|term| {
                    let cwd = workspace_branch::folder(term)?.to_owned();
                    let state = (cwd, workspace_branch::busy(term), term.turn);
                    Some((term.address.clone(), state))
                })
                .collect()
        } else {
            HashMap::new()
        };
        let before = self.branch.answers.len();
        self.branch
            .checks
            .retain(|address, _| live.contains_key(address));
        self.branch
            .answers
            .retain(|address, _| live.contains_key(address));
        if self.branch.answers.len() < before && self.apply_branch_overlay() {
            self.sched.mark_dirty(now);
        }
        if !enabled
            || self.branch.req_rx.is_some()
            || !matches!(self.view.link, Link::Online)
            || !matches!(self.view.rpc, Link::Online)
        {
            self.branch.due = None;
            return;
        }
        let mut asks = BTreeSet::new();
        let mut asked = Vec::new();
        for (address, (cwd, busy, turn)) in &live {
            let last = self.branch.checks.get(address);
            if workspace_branch::recheck(last, cwd, (*busy, *turn), now) {
                asks.insert(Ask {
                    machine: crate::project::machine_of(address).map(str::to_owned),
                    cwd: cwd.clone(),
                });
                asked.push(address);
            } else if let Some(last) = self.branch.checks.get_mut(address) {
                // Keep the edges current: the next change compares
                // against now, not against the last ask.
                last.busy = *busy;
                last.turn = last.turn.max(*turn);
            }
        }
        if !asks.is_empty() && self.branch.tx.try_send(asks.into_iter().collect()).is_err() {
            // The worker is behind: try again soon, nothing stamped.
            self.branch.due = Some(now + RETRY);
            return;
        }
        for address in asked {
            let (cwd, busy, turn) = &live[address];
            // A repo stays one (for the fallback) until git says no.
            let repo = self
                .branch
                .checks
                .get(address)
                .filter(|last| last.cwd == *cwd)
                .is_none_or(|last| last.repo);
            let check = Check {
                cwd: cwd.clone(),
                busy: *busy,
                turn: *turn,
                at: now,
                repo,
            };
            self.branch.checks.insert(address.clone(), check);
        }
        self.branch.due = workspace_branch::next_due(&self.branch.checks);
    }

    /// An answer landed: it applies to every terminal still in that
    /// folder on that machine; one that moved on waits for its own.
    pub(super) fn on_branch_reply(&mut self, reply: Reply) {
        let mut changed = false;
        for (address, check) in &mut self.branch.checks {
            if check.cwd != reply.ask.cwd
                || crate::project::machine_of(address) != reply.ask.machine.as_deref()
            {
                continue;
            }
            check.repo = reply.answer.repo;
            if self.branch.answers.get(address) != Some(&reply.answer.branch) {
                self.branch
                    .answers
                    .insert(address.clone(), reply.answer.branch.clone());
                changed = true;
            }
        }
        self.branch.due = workspace_branch::next_due(&self.branch.checks);
        if changed && self.apply_branch_overlay() {
            self.sched.mark_dirty(Instant::now());
        }
    }

    /// Fill each probed workspace's branch from its terminals' answers:
    /// the selected member's, else the first member with an answer (the
    /// rule the core's facts use). A workspace with any member carrying
    /// the core's `repository` keeps the core's value. Returns whether
    /// anything changed.
    pub(super) fn apply_branch_overlay(&mut self) -> bool {
        if !workspace_branch::enabled(&self.view.features) {
            return false;
        }
        let mut changed = false;
        let selected = self.focused.as_deref();
        for endpoint in &mut self.projection.endpoints {
            let Some(snapshot) = endpoint.snapshot.as_deref_mut() else {
                continue;
            };
            for workspace in &mut snapshot.workspaces {
                if core_facts(&self.view, &snapshot.panes, &workspace.workspace_id) {
                    continue;
                }
                let members: Vec<&str> = snapshot
                    .panes
                    .iter()
                    .filter(|pane| pane.workspace_id == workspace.workspace_id)
                    .map(|pane| pane.pane_id.as_str())
                    .collect();
                let answered = |id: &&str| self.branch.answers.contains_key(*id);
                let pick = selected
                    .filter(|id| members.contains(id))
                    .filter(answered)
                    .or_else(|| members.iter().copied().find(answered));
                let branch = pick
                    .and_then(|id| self.branch.answers.get(id))
                    .and_then(|branch| branch.as_deref())
                    .map(crate::sidebar::clean);
                if workspace.branch != branch {
                    workspace.branch = branch;
                    changed = true;
                }
            }
        }
        if changed {
            self.presentation.refresh_active(&mut self.projection);
        }
        changed
    }
}

/// Whether a workspace's branch is the core's own fact, not the probe's:
/// the core advertises `repository_facts`, or a member carries
/// `repository`. Only the core's branch marks a Git checkout for the
/// worktree menu items; the probe never enables them.
pub(super) fn core_branch(view: &View, panes: &[ClientShellPane], workspace_id: &str) -> bool {
    !workspace_branch::enabled(&view.features) || core_facts(view, panes, workspace_id)
}

/// Whether any member terminal of the workspace carries the core's
/// `repository` facts.
fn core_facts(view: &View, panes: &[ClientShellPane], workspace_id: &str) -> bool {
    panes
        .iter()
        .filter(|pane| pane.workspace_id == workspace_id)
        .any(|pane| {
            view.inventory
                .get(&pane.pane_id)
                .is_some_and(|term| term.repository.is_some())
        })
}
