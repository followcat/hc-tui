//! Bounded, owned RPC work. Only CAS conflicts rebase and retry; ambiguous
//! writes and terminal creation are never automatically replayed.
mod adoption;
mod claude_reply;
mod default_workspace;
mod edit;
mod herdr_app;
mod keep;
mod rebase;
mod rpc;
mod rpc_actions;
mod space_order;
mod worktree;
mod worktree_submodules;

use crate::structure::Document;
pub use claude_reply::ClaudeReply;
pub use edit::{Change, Edit, LocalLayoutEffect, tab_key};
use hc_proto::{terminal::RunParams, watch::OpenRpc};
pub use space_order::SpaceMove;
use std::collections::{BTreeMap, BTreeSet};
use tokio::{sync::mpsc, task::JoinHandle};

#[derive(Clone)]
pub struct Creation {
    pub params: RunParams,
    pub edit: Edit,
    pub promotion: Option<Promotion>,
    /// Adoption written for a brand-new workspace: records its stable
    /// identity and chosen label. `None` for creates inside existing spaces.
    pub space_adoption: Option<crate::structure::Adoption>,
    pub order: Vec<String>,
    /// Report the spawned terminal on `Written.created` — the `pane`
    /// command tracks it as an overlay that restores on exit.
    pub report_created: bool,
    /// Opt-in: register newly created spaces and single-terminal tabs in `herdr-app`.
    pub register_herdr_app: bool,
    /// Set for the default workspace of an empty core: the terminals seen when
    /// it was found empty. The create stands down when another client is first.
    pub only_if_empty: Option<BTreeMap<String, u64>>,
}

#[derive(Clone)]
pub struct Promotion {
    pub key: String,
    pub proposal: crate::structure::Adoption,
    pub members: Vec<Member>,
    /// Proposed tab-layout keys whose stored raw mapping belonged to a live
    /// terminal outside this batch at construction time. Agreement overwrites
    /// only while the stored mapping is still that exact raw value; every
    /// other concurrent or stored mapping keeps winning.
    pub stale_tabs: BTreeMap<String, String>,
}

impl Promotion {
    /// The proposed tab keys and stored raw values that were stale under the
    /// stored adoption at construction time: each raw tab is carried by a
    /// live terminal of the same machine outside `members`. Finished
    /// terminals, other machines and members of the current batch never make
    /// a key stale.
    pub(crate) fn stale_tabs(
        document: &Document,
        inventory: &hc_proto::inventory::Inventory,
        machine: Option<&str>,
        key: &str,
        proposal: &crate::structure::Adoption,
        members: &[Member],
    ) -> BTreeMap<String, String> {
        let Some(stored) = document.adoptions.get(key) else {
            return BTreeMap::new();
        };
        let members = members
            .iter()
            .map(|member| member.terminal.as_str())
            .collect::<BTreeSet<_>>();
        proposal
            .tabs
            .keys()
            .filter_map(|key| {
                let raw = stored.tabs.get(key)?;
                let stale = inventory.terminals().values().any(|terminal| {
                    terminal.state == "live"
                        && terminal.address.split_once('/').map(|(machine, _)| machine) == machine
                        && !members.contains(terminal.address.as_str())
                        && terminal.labels.get("herdr.tab") == Some(raw)
                });
                stale.then(|| (key.clone(), raw.clone()))
            })
            .collect()
    }
}

#[derive(Clone)]
pub struct Member {
    pub terminal: String,
    pub tab: String,
    pub labels: BTreeMap<String, String>,
}

pub enum Action {
    Edit(Edit),
    Create(Box<Creation>),
    Close {
        terminals: Vec<(String, u64)>,
        memberships: BTreeMap<String, (String, String)>,
        fallback: BTreeMap<String, crate::structure::TabLayout>,
        next: Option<String>,
    },
    RenamePane {
        terminal: String,
        created_ms: u64,
        name: String,
    },
    /// Persist a workspace label in the owned document's adoptions. `key` is
    /// the workspace's pre-canonical layout key; the proposal preserves the
    /// space's stable identity and only the name fields are overwritten.
    RenameSpace {
        key: String,
        proposal: crate::structure::Adoption,
    },
    /// Reorder a machine's workspaces in the owned document.
    MoveSpaces(SpaceMove),
    /// Machine management RPCs — no foreign document is touched. The
    /// reference TUI has no machine dialogs (parity.md).
    Machine(MachineOp),
    /// Read-only `network.status` fetch for the Machines popup (hc-tui only).
    NetworkStatus,
    /// Agent-menu operations — hc-tui extensions (parity.md). Each
    /// verifies the terminal's incarnation (`created_ms`) before acting,
    /// like `Close`.
    SendLine {
        terminal: String,
        created_ms: u64,
        text: String,
    },
    Interrupt {
        terminal: String,
        created_ms: u64,
    },
    Keep {
        terminal: String,
        created_ms: u64,
    },
    /// herdr-app's park: drop the `herdr.space`/`herdr.tab` placement
    /// labels, then `terminal.keep keep=false`.
    Park {
        terminal: String,
        created_ms: u64,
    },
    Kill {
        terminal: String,
        created_ms: u64,
        /// Popup teardown can lose the race to the core's `rm` cleanup.
        allow_gone: bool,
    },
    /// `machine.exec` — the `type = "shell"` custom command. Fire and
    /// report; the line runs in that machine's shell.
    Exec {
        line: String,
        machine: Option<String>,
    },
    /// Claude Code's own text under the pointer, read from its transcript
    /// through one read-only `machine.exec` (hc-tui only).
    ReadClaudeReply(Box<ClaudeReply>),
    /// `terminal.run` for the floating popup — the terminal is labeled
    /// `hc-tui.popup` so the projection keeps it out of the sidebar.
    RunPopup {
        params: RunParams,
    },
    /// Write a bounded scrollback snapshot to a private (`0600`) temp file on
    /// `machine` via `machine.exec` stdin (`input`) and open an ephemeral
    /// editor popup with a shell `trap` cleanup wrapper.
    EditScrollback {
        content: Vec<u8>,
        line: Option<u32>,
        cwd: Option<String>,
        machine: Option<String>,
        env: BTreeMap<String, String>,
        size: Option<hc_proto::terminal::InitialSize>,
        display: Option<hc_proto::terminal::Display>,
    },
    /// Peek keep-as-tab: label the terminal into a fresh tab of the space,
    /// CAS the layout, then `terminal.keep keep=true` — herdr-app's
    /// `terminal.keep` from the peek bar (Apache-2.0 semantics). With a
    /// `promotion` (a hidden worker kept into a folder space) the space's
    /// adoption is agreed first and the terminal is labelled with the agreed
    /// identity; see `keep::run`.
    PeekKeep {
        edit: Edit,
        terminal: String,
        created_ms: u64,
        labels: BTreeMap<String, String>,
        order: Vec<String>,
        promotion: Option<Box<Promotion>>,
    },
    /// Drop a dead terminal out of the layout: the `pane` command's
    /// overlay restore (reference `restore_overlay_after_exit`).
    Forget {
        terminal: String,
        created_ms: u64,
    },
    /// `terminal.put` — the R9 image-paste upload: write the image next
    /// to the terminal so the returned path can be pasted into it.
    /// `bytes` is the raw image; the incarnation check matches
    /// `Kill`/`SendLine`. `pieces` asks for the acknowledged
    /// `put_begin`/`put_chunk`/`put_finish` path, used when the core
    /// advertises `put_chunks` and the image crosses an SSH link.
    PutImage {
        terminal: String,
        created_ms: u64,
        name: String,
        bytes: Vec<u8>,
        pieces: bool,
    },
    /// Read-only git facts for a worktree overlay (issue #129), on the
    /// workspace's machine through `machine.exec`. `home` is this
    /// client's home when the core runs on this machine; `None` probes
    /// the machine's own home.
    WorktreePrepare {
        kind: WorktreeKind,
        workspace_id: String,
        machine: Option<String>,
        folder: String,
        directory: String,
        home: Option<String>,
    },
    /// `git worktree add`: an existing branch is checked out, a new one
    /// starts from `HEAD`. The caller opens the workspace on success.
    WorktreeAdd {
        machine: Option<String>,
        repo_root: String,
        path: String,
        branch: String,
    },
    /// The remove safety re-checks (status, submodules, lock) alone, on
    /// the confirm and before the space's terminals close (herdr-app's
    /// order). `dirty_at_open`/`unpushed_at_open` are the consent shown.
    WorktreeRecheck {
        machine: Option<String>,
        repo_root: String,
        path: String,
        consent: RemoveConsent,
    },
    /// `git worktree remove` after the space's terminals exited: the
    /// herdr-app safety re-checks (status, submodules, lock) run first,
    /// then the removal keeps the branch. `consent` is what the overlay
    /// showed.
    WorktreeRemove {
        machine: Option<String>,
        repo_root: String,
        path: String,
        force: bool,
        consent: RemoveConsent,
    },
}

/// Monotonic identifier assigned to every submitted operation so completions
/// across concurrent lanes always correlate to their exact initiating state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct ActionId(pub u64);

/// Execution lane inside [`Store`]: interactive layout/control actions never
/// stall behind slow git worktree operations, multi-megabyte transfers, or
/// scrollback editor launches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lane {
    Interactive,
    Worktree,
    Transfer,
    Editor,
}

impl Action {
    pub fn lane(&self) -> Lane {
        match self {
            Action::WorktreePrepare { .. }
            | Action::WorktreeAdd { .. }
            | Action::WorktreeRecheck { .. }
            | Action::WorktreeRemove { .. } => Lane::Worktree,
            Action::PutImage { .. } => Lane::Transfer,
            Action::EditScrollback { .. } => Lane::Editor,
            _ => Lane::Interactive,
        }
    }

    /// Whether this action mutates the shared layout document (`hc-tui`) and
    /// therefore must pause focus/geometry settling until it completes.
    pub fn affects_layout(&self) -> bool {
        matches!(
            self,
            Action::Edit(_)
                | Action::Create(_)
                | Action::Close { .. }
                | Action::RenameSpace { .. }
                | Action::MoveSpaces(_)
                | Action::PeekKeep { .. }
                | Action::Forget { .. }
        )
    }
}

/// What the remove confirmation showed. A re-check that finds more risk
/// than this asks for consent again instead of removing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RemoveConsent {
    pub dirty: bool,
    pub unpushed: Vec<String>,
    /// How many initialized submodules the checkout had; git forces
    /// their removal.
    pub submodules: usize,
}

/// Which worktree overlay a prepare step feeds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorktreeKind {
    New,
    Open,
    Remove,
}

/// The facts a worktree overlay opens with. `entries` carries the
/// porcelain list for `Open`; `dirty`/`locked`/`unpushed` the remove
/// safety checks (herdr-app `defaults/mods/worktree/main.js`).
pub struct WorktreePrep {
    pub kind: WorktreeKind,
    pub facts: crate::worktree::RepoFacts,
    /// The configured worktrees root, tilde-expanded on the machine.
    pub directory: String,
    pub entries: Vec<crate::worktree::WorktreeEntry>,
    pub dirty: bool,
    pub locked: Option<String>,
    pub unpushed: Vec<String>,
    /// Initialized submodules; git forces their removal.
    pub submodules: usize,
}

/// What a store request produced. `Written` carries the confirmed layout
/// version like before; `Ran` reports a created terminal's address and
/// its `created_ms` — the incarnation the owner-gone kill matches.
pub enum Outcome {
    Written(Box<Written>),
    Ran(String, u64),
    Done,
    /// The exact text to copy; `None` when the clicked line matched none.
    ClaudeReply(Option<String>),
    /// A `terminal.put` landed: the terminal it wrote beside, its verified
    /// incarnation (`created_ms`), plus the path the core returned.
    Put {
        terminal: String,
        created_ms: u64,
        path: String,
    },
    /// A `machine.connect` (or `machine.block`) succeeded on `core`; the UI
    /// uses this to trigger an immediate `machine.list` refresh when still
    /// viewing the same core.
    MachineConnected {
        core: String,
    },
    /// A `network.status` fetch landed for `core`.
    NetworkStatus {
        core: String,
        status: Box<hc_proto::machine::NetworkStatusResult>,
    },
    /// Worktree prepare facts landed; `core` fences a reconnect like
    /// `Written`.
    WorktreePrepared {
        core: String,
        workspace_id: String,
        prep: Box<WorktreePrep>,
    },
    /// The checkout exists; the caller opens a workspace on `path`.
    WorktreeAdded {
        core: String,
        path: String,
        machine: Option<String>,
    },
    /// The remove re-checks passed: the caller may close the terminals.
    WorktreeRemoveChecked {
        core: String,
    },
    /// The checkout was removed; the branch stays.
    WorktreeRemoved {
        core: String,
    },
    /// Risk appeared since the remove overlay opened: the caller shows
    /// the new warnings and asks for consent again (herdr-app's
    /// "It changed since this opened").
    WorktreeRemoveChanged {
        core: String,
        dirty: bool,
        unpushed: Vec<String>,
        submodules: usize,
    },
}

#[cfg(test)]
impl Outcome {
    /// Test shortcut for the common `Written` expectation.
    pub(crate) fn unwrap_written(self) -> Written {
        match self {
            Self::Written(written) => *written,
            _ => panic!("expected a Written outcome"),
        }
    }
}

pub enum MachineOp {
    Add { target: String },
    Connect { machine: String },
    Rename { machine: String, new_name: String },
    Remove { machine: String, ssh_only: bool },
    Block { machine: String, off: bool },
}

pub struct Request {
    pub id: ActionId,
    pub core: String,
    pub action: Action,
}

/// One completed operation paired with its submitting [`ActionId`] and core id.
pub struct Completion {
    pub id: ActionId,
    pub core: String,
    pub result: Result<Outcome, String>,
}

pub struct Written {
    pub core: String,
    pub document: Document,
    pub version: u64,
    /// The terminal a `Create` spawned, when the creation asked for it
    /// (`keys.command` type="pane" tracks it as the overlay pane).
    pub created: Option<String>,
    /// Local focus and geometry intention produced by this operation.
    pub local_effect: LocalLayoutEffect,
    /// Non-fatal warning when post-creation `herdr-app` registration could not run.
    pub herdr_app_warning: Option<String>,
}

/// Events emitted by [`Store`]: either a single completed action or an
/// unexpected termination of one execution lane.
pub enum StoreEvent {
    Completed(Completion),
    LaneStopped { lane: Lane },
}

struct QueuedRequest {
    request: Request,
    /// When the action was submitted, used to bound stale queued work while
    /// still granting a minimum execution window after brief lane stalls.
    submitted_at: std::time::Instant,
    /// Per-action execution budget.
    budget: std::time::Duration,
}

/// Client-side scheduler for deferred cleanup of unclaimed scrollback snapshots.
///
/// `herdr-core`'s `machine.exec` tears down its entire process group as soon as
/// the command exits, so a remote background `sleep` reaper cannot outlive the
/// snapshot-writing exec. Scheduling expiry from the client keeps `.unclaimed`
/// snapshots bounded even when `terminal.run` fails ambiguously or times out.
#[derive(Clone)]
pub(super) struct ScrollbackExpiry {
    tx: mpsc::Sender<(String, Option<String>)>,
}

impl ScrollbackExpiry {
    pub(super) fn schedule(&self, path: String, machine: Option<String>) {
        let _ = self.tx.try_send((path, machine));
    }
}

const SCROLLBACK_UNCLAIMED_TTL: std::time::Duration = std::time::Duration::from_secs(120);
const MAX_PENDING_SCROLLBACK_EXPIRIES: usize = 16;
const MAX_LANE_RESPAWNS: u8 = 3;
const MIN_QUEUED_EXEC_BUDGET: std::time::Duration = std::time::Duration::from_secs(5);

pub struct Store {
    open: OpenRpc,
    interactive: mpsc::Sender<QueuedRequest>,
    worktree: mpsc::Sender<QueuedRequest>,
    transfer: mpsc::Sender<QueuedRequest>,
    editor: mpsc::Sender<QueuedRequest>,
    result_tx: mpsc::Sender<Completion>,
    pub results: mpsc::Receiver<Completion>,
    lane_stopped_tx: mpsc::Sender<Lane>,
    lane_stopped: mpsc::Receiver<Lane>,
    lane_stopped_open: bool,
    lane_respawns: [u8; 4],
    scrollback_expiry: ScrollbackExpiry,
    expiry_task: JoinHandle<()>,
    tasks: [JoinHandle<()>; 4],
}

/// The per-action deadline: `PutImage` pushes up to ~11 MB of base64
/// through the link, so it borrows the protocol call-timeout scale
/// (hc-proto's `CALL_TIMEOUT` = 120 s) instead of the interactive
/// default. `WorktreeAdd` checks out a whole tree on the machine, and runs
/// on its own lane so interactive layout/control actions never queue behind it.
/// Multi-target `Close` scales with target count so large remote workspaces do
/// not time out mid-loop.
fn action_deadline(action: &Action) -> std::time::Duration {
    match action {
        Action::Create(creation) if creation.register_herdr_app => {
            std::time::Duration::from_secs(20)
        }
        Action::Close { terminals, .. } => {
            let extra = terminals.len().saturating_sub(1) as u64;
            std::time::Duration::from_secs(15u64.saturating_add(extra.saturating_mul(2)).min(60))
        }
        Action::EditScrollback { .. } => std::time::Duration::from_secs(55),
        Action::PutImage { .. } => std::time::Duration::from_secs(120),
        Action::WorktreeAdd { .. } => std::time::Duration::from_secs(130),
        Action::WorktreePrepare { .. } => std::time::Duration::from_secs(30),
        Action::WorktreeRecheck { .. } => std::time::Duration::from_secs(30),
        Action::WorktreeRemove { .. } => std::time::Duration::from_secs(180),
        _ => std::time::Duration::from_secs(15),
    }
}

fn lane_index(lane: Lane) -> usize {
    match lane {
        Lane::Interactive => 0,
        Lane::Worktree => 1,
        Lane::Transfer => 2,
        Lane::Editor => 3,
    }
}

fn lane_capacity(lane: Lane) -> usize {
    match lane {
        Lane::Interactive => 16,
        Lane::Worktree => 8,
        Lane::Transfer => 8,
        Lane::Editor => 4,
    }
}

fn spawn_scrollback_expiry(
    open: OpenRpc,
    mut rx: mpsc::Receiver<(String, Option<String>)>,
    ttl: std::time::Duration,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut timers = tokio::task::JoinSet::new();
        loop {
            tokio::select! {
                Some(_) = timers.join_next(), if !timers.is_empty() => {}
                item = rx.recv() => {
                    let Some((path, machine)) = item else {
                        break;
                    };
                    if timers.len() >= MAX_PENDING_SCROLLBACK_EXPIRIES {
                        continue;
                    }
                    let open = open.clone();
                    timers.spawn(async move {
                        tokio::time::sleep(ttl).await;
                        rpc_actions::cleanup_unclaimed_scrollback_with_retry(&open, path, machine)
                            .await;
                    });
                }
            }
        }
    })
}

struct LaneGuard {
    lane: Lane,
    stopped_tx: mpsc::Sender<Lane>,
    clean_exit: bool,
}

impl Drop for LaneGuard {
    fn drop(&mut self) {
        if !self.clean_exit {
            let _ = self.stopped_tx.try_send(self.lane);
        }
    }
}

fn spawn_lane(
    lane: Lane,
    open: OpenRpc,
    mut receive: mpsc::Receiver<QueuedRequest>,
    result_tx: mpsc::Sender<Completion>,
    lane_stopped_tx: mpsc::Sender<Lane>,
    scrollback_expiry: ScrollbackExpiry,
) -> JoinHandle<()> {
    let guard = LaneGuard {
        lane,
        stopped_tx: lane_stopped_tx,
        clean_exit: false,
    };
    tokio::spawn(async move {
        let mut guard = guard;
        let mut client = None;
        while let Some(queued) = receive.recv().await {
            let id = queued.request.id;
            let core = queued.request.core.clone();
            let now = std::time::Instant::now();
            let queue_age = now.saturating_duration_since(queued.submitted_at);
            let strict_submission_deadline =
                matches!(queued.request.action, Action::EditScrollback { .. });
            let exec_budget = if strict_submission_deadline {
                queued.budget.saturating_sub(queue_age)
            } else if queue_age >= queued.budget.saturating_mul(2) {
                std::time::Duration::ZERO
            } else {
                queued
                    .budget
                    .saturating_sub(queue_age)
                    .max(MIN_QUEUED_EXEC_BUDGET.min(queued.budget))
            };
            let work = if exec_budget.is_zero() {
                Err("Action timed out while queued; it was not executed.".into())
            } else {
                tokio::time::timeout(
                    exec_budget,
                    rpc::run(&open, &mut client, queued.request, &scrollback_expiry),
                )
                .await
                .unwrap_or_else(|_| {
                    Err("Action timed out; its outcome may be unknown. It was not replayed.".into())
                })
            };
            if work.is_err() {
                client = None;
            }
            if result_tx
                .send(Completion {
                    id,
                    core,
                    result: work,
                })
                .await
                .is_err()
            {
                break;
            }
        }
        guard.clean_exit = true;
    })
}

impl Store {
    pub fn new(open: OpenRpc) -> Self {
        Self::new_with_scrollback_ttl(open, SCROLLBACK_UNCLAIMED_TTL)
    }

    pub(crate) fn new_with_scrollback_ttl(open: OpenRpc, ttl: std::time::Duration) -> Self {
        // Production passes `hc_proto::client::shared_rpc`, so all four lanes
        // share one framed connection; single-wire unit tests pass a direct
        // opener so dropping `client` on failure closes the wire cleanly.
        let (interactive_tx, interactive_rx) =
            mpsc::channel::<QueuedRequest>(lane_capacity(Lane::Interactive));
        let (worktree_tx, worktree_rx) =
            mpsc::channel::<QueuedRequest>(lane_capacity(Lane::Worktree));
        let (transfer_tx, transfer_rx) =
            mpsc::channel::<QueuedRequest>(lane_capacity(Lane::Transfer));
        let (editor_tx, editor_rx) = mpsc::channel::<QueuedRequest>(lane_capacity(Lane::Editor));
        let (result_tx, results) = mpsc::channel(32);
        let (lane_stopped_tx, lane_stopped) = mpsc::channel(8);
        let (expiry_tx, expiry_rx) = mpsc::channel(MAX_PENDING_SCROLLBACK_EXPIRIES);
        let scrollback_expiry = ScrollbackExpiry { tx: expiry_tx };
        let expiry_task = spawn_scrollback_expiry(open.clone(), expiry_rx, ttl);
        let tasks = [
            spawn_lane(
                Lane::Interactive,
                open.clone(),
                interactive_rx,
                result_tx.clone(),
                lane_stopped_tx.clone(),
                scrollback_expiry.clone(),
            ),
            spawn_lane(
                Lane::Worktree,
                open.clone(),
                worktree_rx,
                result_tx.clone(),
                lane_stopped_tx.clone(),
                scrollback_expiry.clone(),
            ),
            spawn_lane(
                Lane::Transfer,
                open.clone(),
                transfer_rx,
                result_tx.clone(),
                lane_stopped_tx.clone(),
                scrollback_expiry.clone(),
            ),
            spawn_lane(
                Lane::Editor,
                open.clone(),
                editor_rx,
                result_tx.clone(),
                lane_stopped_tx.clone(),
                scrollback_expiry.clone(),
            ),
        ];
        Self {
            open,
            interactive: interactive_tx,
            worktree: worktree_tx,
            transfer: transfer_tx,
            editor: editor_tx,
            result_tx,
            results,
            lane_stopped_tx,
            lane_stopped,
            lane_stopped_open: true,
            lane_respawns: [0; 4],
            scrollback_expiry,
            expiry_task,
            tasks,
        }
    }

    /// Respawns a stopped execution lane up to [`MAX_LANE_RESPAWNS`] times so a
    /// transient worker panic does not wedge the UI until restart, while still
    /// failing closed against a crash loop.
    pub fn respawn_lane(&mut self, lane: Lane) -> bool {
        let idx = lane_index(lane);
        if self.lane_respawns[idx] >= MAX_LANE_RESPAWNS {
            return false;
        }
        self.lane_respawns[idx] = self.lane_respawns[idx].saturating_add(1);
        let (tx, rx) = mpsc::channel::<QueuedRequest>(lane_capacity(lane));
        match lane {
            Lane::Interactive => self.interactive = tx,
            Lane::Worktree => self.worktree = tx,
            Lane::Transfer => self.transfer = tx,
            Lane::Editor => self.editor = tx,
        }
        self.tasks[idx].abort();
        self.tasks[idx] = spawn_lane(
            lane,
            self.open.clone(),
            rx,
            self.result_tx.clone(),
            self.lane_stopped_tx.clone(),
            self.scrollback_expiry.clone(),
        );
        true
    }

    pub fn submit(&self, request: Request) -> Result<(), String> {
        let sender = match request.action.lane() {
            Lane::Interactive => &self.interactive,
            Lane::Worktree => &self.worktree,
            Lane::Transfer => &self.transfer,
            Lane::Editor => &self.editor,
        };
        let budget = action_deadline(&request.action);
        let submitted_at = std::time::Instant::now();
        sender
            .try_send(QueuedRequest {
                request,
                submitted_at,
                budget,
            })
            .map_err(|err| match err {
                mpsc::error::TrySendError::Full(_) => {
                    "Actions are busy; try again after the pending action finishes".into()
                }
                mpsc::error::TrySendError::Closed(_) => "The action worker stopped".into(),
            })
    }

    /// Receive either a completed operation or a per-lane unexpected exit.
    /// Already-queued completions drain before lane-stop notifications so work
    /// finished prior to a crash is not falsely retired.
    pub async fn recv_event(&mut self) -> Option<StoreEvent> {
        if let Ok(item) = self.results.try_recv() {
            return Some(StoreEvent::Completed(item));
        }
        loop {
            tokio::select! {
                biased;
                item = self.results.recv() => {
                    if let Some(item) = item {
                        return Some(StoreEvent::Completed(item));
                    }
                    if self.lane_stopped_open {
                        if let Some(lane) = self.lane_stopped.recv().await {
                            return Some(StoreEvent::LaneStopped { lane });
                        }
                        self.lane_stopped_open = false;
                    }
                    return None;
                }
                lane = self.lane_stopped.recv(), if self.lane_stopped_open => match lane {
                    Some(lane) => return Some(StoreEvent::LaneStopped { lane }),
                    None => self.lane_stopped_open = false,
                },
            }
        }
    }

    #[cfg(test)]
    pub fn abort_lane_for_test(&self, lane: Lane) {
        self.tasks[lane_index(lane)].abort();
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        self.expiry_task.abort();
        for task in &self.tasks {
            task.abort();
        }
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod action_tests;

#[cfg(test)]
mod machine_tests;

#[cfg(test)]
mod creation_tests;

#[cfg(test)]
mod herdr_app_tests;

#[cfg(test)]
mod ratio_tests;

#[cfg(test)]
mod rebase_tests;

#[cfg(test)]
mod keep_tests;
