//! Shared fixtures for the worker-popup tests: parent/worker trees, scripted
//! inventory edits, popup setup, and small mouse/key helpers.
use super::agent_fixtures::grouped_app;
use super::image_paste::{core_id, operations};
use super::*;
use crate::app::float::FloatKey;
use crate::config::{CustomCommandAction, CustomCommandKeybind};
use crate::popup_size::PopupSize;
use crate::sidebar::fixture::{agent, machine};
use hc_proto::terminal::Terminal;

pub(super) use super::agent_fixtures::{press, spaced};

/// A blocked worker of `parent`, named as the neutral fixture workers are.
#[rustfmt::skip]
pub(super) fn child(address: &str, parent: &str, created_ms: u64) -> Terminal {
    let mut terminal = agent(address, "blocked");
    terminal.created_ms = created_ms;
    terminal.parent = Some(parent.into());
    terminal.name = Some("bwau-1".into());
    terminal
}

/// An app grouped by space with nesting on, so a worker's row nests under
/// its parent's.
#[rustfmt::skip]
pub(super) fn row_app(terms: Vec<Terminal>, machines: Vec<hc_proto::machine::MachineView>) -> App {
    let mut app = grouped_app(terms, machines);
    app.refresh_projection();
    app
}

#[rustfmt::skip]
pub(super) fn opened(app: &App) -> Option<&str> {
    app.worker_popup_terminal()
}

/// Space `S` holds parent `t3` and worker `t5`; space `U` holds `t9`.
#[rustfmt::skip]
pub(super) fn single() -> App {
    row_app(vec![spaced("t3", "S", 0), child("t5", "t3", 1), spaced("t9", "U", 2),], vec![])
}

/// Local `t1`, and remote parent `host-a/t3` with worker `host-a/t5`.
#[rustfmt::skip]
pub(super) fn multi() -> App {
    row_app(vec![spaced("t1", "one", 0), spaced("host-a/t3", "S", 0), child("host-a/t5", "host-a/t3", 1),],
        vec![machine("host-a", "connected")])
}

#[rustfmt::skip]
pub(super) fn focus(app: &mut App, terminal: &str) {
    app.focused = Some(terminal.into());
    app.refresh_projection();
}

#[rustfmt::skip]
pub(super) fn draw(app: &mut App) {
    draw_to(app, 120, 40);
}

#[rustfmt::skip]
pub(super) fn agent_row(app: &App, id: &str) -> ratatui::layout::Rect {
    app.hit_map.agents.iter().find(|(_, row)| row == id).unwrap_or_else(|| panic!("no row for {id}")).0
}

#[rustfmt::skip]
pub(super) fn click_agent(app: &mut App, id: &str) {
    press(app, agent_row(app, id));
}

/// Popup setup in one builder: open the worker, optionally count operations
/// and/or draw the hit map, then hand the app and receiver back.
#[rustfmt::skip]
pub(super) struct PopupSetup {
    app: App, rx: Option<mpsc::Receiver<crate::testcore::FakeCore>>, }

impl PopupSetup {
    pub(super) fn open(mut app: App, worker: &str) -> Self {
        if app.focused.is_none() {
            app.focused = Some("t3".into());
        }
        app.refresh_projection();
        app.open_worker_popup(worker.into());
        Self { app, rx: None }
    }

    pub(super) fn counted(mut self) -> Self {
        let rx = operations(&mut self.app);
        core_id(&mut self.app, "core-fake-1");
        self.rx = Some(rx);
        self
    }

    pub(super) fn drawn(mut self) -> Self {
        draw(&mut self.app);
        self
    }

    pub(super) fn finish(self) -> (App, Option<mpsc::Receiver<crate::testcore::FakeCore>>) {
        (self.app, self.rx)
    }
}

/// The inventory with `extra` records added, republished and reconciled.
#[rustfmt::skip]
pub(super) fn publish_with(app: &mut App, extra: Vec<Terminal>) {
    let mut terms: Vec<_> = app.view.inventory.terminals().values().cloned().collect();
    terms.extend(extra);
    publish_terms(app, terms);
}

/// Replace the inventory with `terms` at the next sequence and reconcile it.
#[rustfmt::skip]
pub(super) fn publish_terms(app: &mut App, terms: Vec<Terminal>) {
    let seq = app.view.inventory.seq() + 1;
    app.view.inventory_mut().replace(seq, terms);
    app.reconcile_published_view();
}

/// Change the inventory under the app with `edit`.
#[rustfmt::skip]
pub(super) fn edit_inventory(app: &mut App, edit: impl FnOnce(&mut Vec<Terminal>)) {
    let mut terms: Vec<_> = app.view.inventory.terminals().values().cloned().collect();
    edit(&mut terms);
    publish_terms(app, terms);
}

/// Mark `terminal` finished in a fresh inventory publish.
#[rustfmt::skip]
pub(super) fn finish_terminal(app: &mut App, terminal: &str) {
    edit_inventory(app, |terms| { for term in terms.iter_mut().filter(|term| term.address == terminal) {
            term.state = "finished".into();
        }
    });
}

/// A popup command keybind for the shell-float fixture.
#[rustfmt::skip]
pub(super) fn command(persistent: bool) -> CustomCommandKeybind {
    CustomCommandKeybind {
        bindings: Default::default(), label: "alt+f".into(), command: "exec \"${SHELL:-sh}\"".into(),
        action: CustomCommandAction::Popup, description: None, width: Some(PopupSize::Percent(80)),
        height: Some(PopupSize::Percent(80)), persistent, local: false, zoom: true, }
}

/// Show a persistent float on the focused tab, as a `Ran` answer would.
#[rustfmt::skip]
pub(super) fn show_float(app: &mut App) -> FloatKey {
    let key = FloatKey {
        owner: app.focused_owner_key().expect("a focused tab"), command: "alt+f".into(), };
    app.show_float(key.clone(), "t8".into(), Some(PopupSize::Percent(80)), Some(PopupSize::Percent(80)), 8);
    let mut float = crate::sidebar::fixture::term("t8");
    float.created_ms = 8;
    float.labels.insert("hc-tui.popup".into(), "1".into());
    publish_with(app, vec![float]);
    key
}

/// Spawn the one-shot command popup fixture as terminal `t8`.
#[rustfmt::skip]
pub(super) fn spawn_command_popup(app: &mut App) {
    app.run_custom_command(&command(false));
    app.on_popup_spawned("t8".into(), 8);
    let mut popup = crate::sidebar::fixture::term("t8");
    popup.created_ms = 8;
    popup.labels.insert("hc-tui.popup".into(), "1".into());
    publish_with(app, vec![popup]);
}
