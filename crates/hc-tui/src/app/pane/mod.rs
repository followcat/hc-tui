// Derived in part from herdr src/pane/terminal.rs (Apache-2.0).
//! One pane connection: attach lifecycle, role (input/observe/size holder),
//! VT state, credit, input backpressure and reattach policy — all owned
//! here so the app loop only sees `PaneEv` events and drawing state.
//!
//! Wire truths this encodes (see the attach docs in `hc-proto` and
//! `docs/runtime.md`):
//! - `observe` is fixed at attach time; a role change is a fresh attach.
//! - `resumed` marks recovery attaches so they don't stamp fresh
//!   ownership activity; a user-initiated switch is `resumed: false`.
//! - RESIZE-before-paint is only guaranteed when the reply confirms
//!   `resize_notifications`; otherwise the core grid comes from
//!   inventory sizes (a documented legacy path — cross-connection
//!   ordering is not guaranteed there, so a resize may apply after
//!   some bytes it precedes).
//! - There is no owner identity on the wire: a core-grid report that
//!   persistently disagrees with our requested size only *suggests*
//!   another client owns it — surfaced as such, never a tug-of-war.
//! - Input is never replayed across terminals or attach incarnations:
//!   keys/paste queue only for the attach generation they were typed
//!   under, and encode only under the fresh post-paint VT.

mod close;
mod down;
mod held;
mod notices;
mod open;
mod pacing;
mod paint_gate;
mod pending_lifecycle;
mod pending_queue;
mod render_cache;
mod repaint;
mod resize_echo;
mod staging;
mod tasks;
mod warm_images;

pub(crate) use render_cache::PaneRenderCache;
#[allow(unused_imports)]
pub use tasks::attach_task;

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

use hc_proto::client::{Attach, AttachError, Output};
use hc_proto::terminal::AttachParams;
use hc_proto::watch::View;
use hc_vt::{Rgb, Vt};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::host::HostFacts;
use crate::sidebar::{Life, classify};

pub(crate) use tasks::{Out, writer_task};

pub use state::*;

/// Human input queued while a pane attaches or its writer is full.
enum Pending {
    /// Ordered viewer control, including state sync before initial input.
    Control(Out),
    /// A key needing the live VT for encoding — the TerminalKey's
    /// text/shifted metadata travels with it until the fresh post-paint
    /// VT does the encode (one route, never a key-plus-text double send).
    Key(crate::app::input::TerminalKey),
    /// Paste text needing the VT's bracketed-paste mode.
    Paste(Vec<u8>),
    /// Mouse event encoded only after the selected wire's fresh paint lands.
    Mouse(u64, hc_vt::MouseInput),
    /// Already-encoded input bytes (a writer queue retry) — bound to
    /// the attach generation that encoded them; never replayed.
    Encoded(Vec<u8>, Option<u64>, bool),
    /// Frozen key encoding retains semantic teardown tracking on writer retry.
    Prepared(Vec<u8>, crate::app::input::TerminalKey),
}

/// A negotiated attach being used.
struct Live {
    held: held::Held,
    spec: Spec,
    attach: Arc<Attach>,
    out: mpsc::Sender<Out>,
    reader: JoinHandle<()>,
    writer: JoinHandle<Result<(), String>>,
    /// Core grid (attach reply → RESIZE events → inventory).
    core_grid: (u16, u16),
    /// The reply's `resize_notifications` — the whole path sends
    /// ordered RESIZE-before-paint. Without it the core grid comes
    /// from inventory sizes (legacy: no cross-connection ordering).
    negotiated: bool,
    /// First-paint gate: the retained screen still shows and input
    /// waits until `?9001` or the bounded fallback releases it —
    /// encoding under the old VT's modes would be wrong.
    paint_gate: paint_gate::PaintGate,
    /// Why a paint wait released without `?9001`, when it did — a
    /// status-line diagnostic, never the red error card.
    paint_fallback: Option<&'static str>,
    paint_started: bool,
    /// Offscreen initial-paint buffer held until `paint_gate` releases.
    staging: Option<staging::Staging>,
    repaint: Option<repaint::Repaint>,
    /// The size we last successfully asked the core for.
    sent_size: Option<(u16, u16)>,
    /// Our resize requests the core grid has not reported back yet.
    resize_echoes: resize_echo::ResizeEchoes,
    /// Latest allocated size awaiting a send (coalesced on Full).
    desired_size: Option<(u16, u16)>,
    /// Focus awaiting a send (coalesced on Full).
    desired_focus: Option<bool>,
    /// Measured display facts coalesce independently of size ownership.
    desired_facts: Option<hc_proto::terminal::Display>,
    sent_facts: Option<hc_proto::terminal::Display>,
    /// Automatic replies the writer queue couldn't take yet.
    pending_reply: VecDeque<Vec<u8>>,
    /// Coalesces `WriterProgress` wakes so at most one is in flight on `ev`.
    writer_progress: Arc<std::sync::atomic::AtomicBool>,
    /// A VT failure worth surfacing (never fatal).
    vt_broken: Option<String>,
}

/// The pane's attach state.
enum State {
    /// Nothing selected.
    Idle,
    /// Open in flight; input already buffers. The `out` channel waits
    /// here for the writer task that `Opened` spawns. `attempts` keeps
    /// the backoff count across the attempt itself; `resumed` tells
    /// `Opened` this is wire recovery, not user-initiated ownership.
    Opening {
        generation: u64,
        spec: Spec,
        task: JoinHandle<()>,
        out: mpsc::Sender<Out>,
        out_rx: mpsc::Receiver<Out>,
        attempts: u32,
        resumed: bool,
        requested_grid: (u16, u16),
        requested_history: u64,
    },
    /// Attached.
    Live(Box<Live>),
    /// Attach/stream failed; a retry is armed at `retry_at`.
    Down {
        spec: Spec,
        reason: String,
        retry_at: Instant,
        attempts: u32,
    },
    /// The target is not attachable (lost, finished, removed): waiting
    /// on the inventory, no retry.
    Gone {
        spec: Spec,
        reason: String,
        /// `true` when nothing on the wire can fix this (the core has
        /// no `terminal.attach`): view publishes must not reattach.
        permanent: bool,
    },
}

/// First attach retry delay; doubles to the cap.
const RETRY_MIN: Duration = Duration::from_millis(250);
const RETRY_MAX: Duration = Duration::from_secs(8);
/// Writer command queue bound.
const OUT_QUEUE: usize = 64;
/// Pending human input bound, in items and bytes.
const PENDING_MAX_ITEMS: usize = 128;
const PENDING_MAX_BYTES: usize = crate::app::input::MAX_INPUT_BYTES;

/// A swapped-out attach parked to drain forwarded input leases: the
/// program saw presses on this wire, so physical key-up releases must
/// return to it. Its tasks keep running — output events stay routed to
/// this struct by generation so its VT tracks live modes (a post-switch
/// `CSI =0u` resets what a release encodes) and credit keeps flowing —
/// while paint, cursor, focus and replies stay isolated to this wire.
struct Parked {
    held: held::Held,
    /// The attach generation this route binds — a terminal reincarnation
    /// gets a new generation, so an old wire is never confused with a
    /// replacement for the same address.
    route: u64,
    /// The terminal this wire served — its failures surface only while
    /// the pane still targets that terminal.
    terminal: String,
    attach: Arc<Attach>,
    out: mpsc::Sender<Out>,
    /// The live VT for this wire — fed parked DATA so releases encode
    /// under the program's current modes.
    vt: Vt,
    /// Input accepted but held behind a Full writer — close drains it
    /// in order before the wire drops; bounded like a live queue.
    pending_input: VecDeque<Out>,
    pending_reply: VecDeque<Vec<u8>>,
    writer_progress: Arc<std::sync::atomic::AtomicBool>,
    reader: JoinHandle<()>,
    writer: JoinHandle<Result<(), String>>,
}

/// A parked route mid-close, owned whole: the `done` task performs the
/// ordered shutdown — pending input through the writer's channel in
/// order, `out` dropped, writer awaited, the transport-write fence
/// crossed, the wire detached, and a `RouteClosed` wake sent. The
/// writer's `AbortHandle` stays here — `done` owns the JoinHandle it
/// awaits, so aborting `done` mid-await would only detach a blocked
/// writer; `writer_abort` cancels it for real.
struct Closing {
    /// The parked generation being closed — `RouteClosed` retires
    /// exactly this entry while idle.
    route: u64,
    /// The terminal this drain served — its failure reports only while
    /// the pane still targets that terminal, never onto a retarget.
    terminal: String,
    done: JoinHandle<Result<(), String>>,
    writer_abort: tokio::task::AbortHandle,
    reader_abort: tokio::task::AbortHandle,
}

impl Drop for Closing {
    fn drop(&mut self) {
        self.writer_abort.abort();
        self.reader_abort.abort();
        self.done.abort();
    }
}

/// The displayed terminal's whole state. `vt` lives outside the state:
/// the last screen stays painted (marked offline/down) until a fresh
/// attach's authoritative paint replaces it.
pub struct Pane {
    state: State,
    close_error: Option<String>,
    /// A drain the close budget evicted loses its queued tail: that is
    /// route-local loss like the reference's revoked connection, so it
    /// shows the same "Input drain failed" notice but must never reach
    /// `close_failure` and end the client.
    dropped_drain: Option<String>,
    input_rejection: Option<String>,
    /// Swapped attaches still draining held-key releases (max a few).
    parked: Vec<Parked>,
    /// Parked routes mid-close: their drain+writer+attach stay owned —
    /// a close feeds accepted pending input through the writer in
    /// order, lets the writer finish queued sends, then drops the wire.
    closing: Vec<Closing>,
    /// Keys actually dispatched to a wire and the generation that took
    /// them (bounded FIFO): a press queued while attaching flushes onto
    /// a reincarnated attach, so the lease's true route is where the
    /// press was sent — never guessed.
    pub(crate) dispatched: VecDeque<(u64, u64)>,
    /// Generation counter: each spawn bumps it; stale events die.
    generation: u64,
    /// The app's pane-event channel (actors clone the sender).
    ev: mpsc::Sender<PaneEv>,
    open: OpenAttach,
    /// The VT/screen — retained across Down and re-Opening for the same
    /// spec; `None` on Idle or after a spec change.
    vt: Option<Vt>,
    /// `true` while `vt` was fed by a wire that stayed live up to the
    /// handover. Only then may the next attach ask for the screen alone
    /// and continue this VT instead of replaying history.
    vt_current: bool,
    /// A screen handed over for the attach this pane is about to open;
    /// `want_retained` stores it; `spawn` installs it, or the app adopts it
    /// at the first paint (`adopt_warm`).
    retained: Option<Retained>,
    /// This attach asked for the screen only: a warm VT must arrive
    /// before its first paint (passed in by `expect_warm`, or already
    /// installed from `retained`).
    await_warm: bool,
    /// The incarnation the awaited VT must belong to.
    warm_expect: Option<WarmVt>,
    /// The surface `vt` last painted into — moves with the VT so a
    /// retained screen keeps its warm cache across pane handoffs.
    render_cache: Option<render_cache::PaneRenderCache>,
    /// The core grid the retained VT renders, when known.
    vt_grid: (u16, u16),
    /// Allocated inner size as last reported by the layout.
    allocated: (u16, u16),
    outer_focus: Option<bool>,
    focus_changed_disconnected: bool,
    allocation_changed_disconnected: bool,
    incarnation: Option<(u64, Option<u32>)>,
    inventory_incarnation: Option<(u64, Option<u32>)>,
    /// The target's grid in the latest inventory, which can trail the grid
    /// an attach reply reports.
    inventory_grid: Option<(u16, u16)>,
    /// The `view.generation` this pane last published against: its bump
    /// means a fresh subscription epoch replaced the link a Down pane
    /// was backing off on — reason to retry at once, not to keep
    /// waiting out a dead wire's backoff.
    view_generation: Option<u64>,
    /// Human input held while attaching / behind a full writer queue.
    /// Bound to this attach generation: a new incarnation drains any
    /// already-encoded leftovers (they belong to the dead wire).
    pending: VecDeque<Pending>,
    pending_bytes: usize,
    /// Input dropped because `pending` was full — surfaced, never silent.
    dropped_input: u64,
    /// The probed outer-terminal facts: seeded into every fresh VT so
    /// `CellColor::Default` and palette entries resolve against the
    /// host's real defaults rather than the VT's built-ins.
    host: HostFacts,
    /// The VT's post-seed colors at creation — the baseline the draw
    /// layer compares against to tell "program changed the default"
    /// from "default equals the host's". `None` until the first VT.
    initial: Option<hc_vt::Colors>,
    /// BELs the program emitted since the app last drained — counted by
    /// the VT's bell hook; the app writes them to the outer terminal.
    /// `pub(crate)` so the app-level byte test can seed a count.
    pub(crate) pending_bells: u64,
    /// Text the program copied (OSC 52) since the app last drained.
    /// `pub(crate)` so the app-level byte test can seed it.
    pub(crate) pending_clipboard: Vec<Vec<u8>>,
    /// Off-tab pacing; the watched flag is `off_tab && fresh paint`.
    pacing: pacing::Pacing,
    /// `[advanced] scrollback_limit_bytes` — the VT budget for every role
    /// that builds one. Set once by the app at construction.
    scrollback_bytes: usize,
    /// `[advanced] attach_history_lines` — the scrollback a cold attach
    /// asks the core to replay. A warm attach asks for the screen only.
    attach_history: u64,
    /// `terminal.kitty_graphics` — whether the VT this pane builds stores
    /// images. Off, programs see a terminal without image support.
    kitty_graphics: bool,
    /// Synchronized-output frames: bytes between `2026h` and `2026l` are
    /// held here until the frame closes, so the VT never shows half of
    /// one.
    sync_output: sync_output::SyncOutput,
    /// Attach attempts made (probe).
    pub attaches: u64,
}

/// What `cell_style` needs to reproduce the reference's
/// `ghostty_default_fg/bg` + `PaletteOverrides`: the VT's defaults at
/// creation (detects a program `OSC 10/11/4` change) and the host's
/// reported defaults (detects "unchanged = transparent over host").
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Paint {
    pub initial_fg: Option<Rgb>,
    pub initial_bg: Option<Rgb>,
    /// Post-seed palette: entries still equal mean "not overridden"
    /// and forward as `Indexed` so the host palette resolves them.
    pub initial_palette: Option<[Rgb; 256]>,
    pub host_fg: Option<Rgb>,
    pub host_bg: Option<Rgb>,
}

impl Pane {
    pub fn new(ev: mpsc::Sender<PaneEv>, open: OpenAttach) -> Pane {
        Pane {
            state: State::Idle,
            close_error: None,
            dropped_drain: None,
            input_rejection: None,
            parked: Vec::new(),
            closing: Vec::new(),
            dispatched: VecDeque::new(),
            generation: 0,
            ev,
            open,
            vt: None,
            vt_current: false,
            retained: None,
            await_warm: false,
            warm_expect: None,
            render_cache: None,
            vt_grid: (80, 24),
            allocated: (80, 24),
            outer_focus: None,
            focus_changed_disconnected: false,
            allocation_changed_disconnected: false,
            incarnation: None,
            inventory_incarnation: None,
            inventory_grid: None,
            view_generation: None,
            pending: VecDeque::new(),
            pending_bytes: 0,
            dropped_input: 0,
            host: HostFacts::default(),
            initial: None,
            pending_bells: 0,
            pending_clipboard: Vec::new(),
            pacing: pacing::Pacing::default(),
            scrollback_bytes: crate::config::DEFAULT_SCROLLBACK_LIMIT_BYTES,
            attach_history: crate::config::DEFAULT_ATTACH_HISTORY_LINES,
            kitty_graphics: false,
            sync_output: sync_output::SyncOutput::default(),
            attaches: 0,
        }
    }

    /// `[advanced] scrollback_limit_bytes`: the VT budget for this pane.
    /// Applies to the VT the next first paint builds; a retained VT keeps
    /// the budget it was created with.
    pub(crate) fn set_scrollback_bytes(&mut self, bytes: usize) {
        self.scrollback_bytes = bytes;
    }

    /// `terminal.kitty_graphics`: applies to the VT the next first paint
    /// builds and, at once, to the VT the pane already holds, so the answer
    /// a program gets always matches what the app will draw.
    pub(crate) fn set_kitty_graphics(&mut self, enabled: bool) {
        if self.kitty_graphics == enabled {
            return;
        }
        self.kitty_graphics = enabled;
        let mut failure = None;
        let staged = match &mut self.state {
            State::Live(live) => match live.staging.as_mut() {
                Some(staging::Staging::Cold(cold)) => Some(&mut cold.vt),
                _ => None,
            },
            _ => None,
        };
        for vt in self.vt.iter_mut().chain(staged) {
            let result = if enabled {
                vt.enable_kitty_graphics()
            } else {
                vt.disable_kitty_graphics()
            };
            if let Err(error) = result {
                failure = Some(format!("kitty graphics: {error}"));
            }
        }
        if let (Some(failure), State::Live(live)) = (failure, &mut self.state) {
            live.vt_broken = Some(failure);
        }
        if !enabled
            && let Some(bytes) = self
                .sync_output
                .enforce_cap(sync_output::SYNC_OUTPUT_MAX_HELD)
        {
            self.apply_released_sync(&bytes, Instant::now());
        }
        // A VT that took the cell pitch can answer an in-band size report.
        self.send_host_fact_replies();
    }

    /// `[advanced] attach_history_lines`: the scrollback a cold attach
    /// asks the core for.
    pub(crate) fn set_attach_history(&mut self, lines: u64) {
        self.attach_history = lines;
    }

    /// Whether this pane's VT stores images, for tests.
    #[cfg(test)]
    pub(crate) fn kitty_graphics_enabled(&self) -> bool {
        self.kitty_graphics
    }

    /// The configured VT budget and cold-open history, for tests.
    #[cfg(test)]
    pub(crate) fn budgets(&self) -> (u64, usize) {
        (self.attach_history, self.scrollback_bytes)
    }

    /// Drain the BEL count this pane's VTs observed — live, parked and
    /// observer wires alike. The reference forwards server-counted
    /// `TerminalBell`s; hc's core has no such message, so the client
    /// counts at the emulator (docs/parity.md).
    pub fn take_bells(&mut self) -> u64 {
        std::mem::take(&mut self.pending_bells)
    }

    /// Drain the text the program copied on this pane's live wire.
    pub fn take_clipboard_writes(&mut self) -> Vec<Vec<u8>> {
        std::mem::take(&mut self.pending_clipboard)
    }

    /// The live wire completed its first paint and keeps it: its VT sees
    /// live program output. An opening or reattaching pane is `false` —
    /// and clears captures on the paint that lands.
    pub fn is_painted(&self) -> bool {
        matches!(&self.state, State::Live(live) if !live.paint_gate.await_paint())
    }
}

/// Aborts a Live attach's tasks — every path that leaves Live calls it
/// (teardown, shutdown, end-of-wire, core Closed/Failed) so no task
/// outlives its generation.
fn leave_live(live: &Live) {
    live.reader.abort();
    live.writer.abort();
}

/// Owned work never outlives the pane: a dropped pane aborts its
/// attach reader and writer even when an explicit shutdown never ran
/// (cancelled futures, panics). Attach teardown itself is bounded —
/// `Attach::drop` detaches without killing the terminal.
impl Drop for Pane {
    fn drop(&mut self) {
        match &self.state {
            State::Opening { task, .. } => task.abort(),
            State::Live(live) => leave_live(live),
            _ => {}
        }
        for parked in &self.parked {
            parked.reader.abort();
            parked.writer.abort();
        }
        for closing in &self.closing {
            closing.writer_abort.abort();
            closing.done.abort();
        }
    }
}

mod cache;
pub(crate) use cache::{Retained, WarmVt};

mod events;
pub(crate) mod input;
mod lifecycle;
mod page_keys;
mod state;

#[cfg(test)]
mod tests;

mod surface;
mod sync_output;
