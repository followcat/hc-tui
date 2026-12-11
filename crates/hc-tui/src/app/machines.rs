//! hc-tui only: the machines popup (`keys.machines`). Enter or a click on a
//! remote machine that is not online runs `hc machine login` in a popup
//! terminal on the core's machine, then sends `machine.connect`. A `--via`
//! machine has nothing to log in to, so it is only connected. The machine
//! menu's Reconnect does the same without opening the popup.
//!
//! Every such state logs in, not only `needs_login`: an ssh that waits for
//! a person (Tailscale SSH check mode) is reported as `unreachable`.
use super::input::{MouseButton, MouseEventKind, MouseInput, TerminalKey};
use super::mouse::contains;
use super::*;
use crate::chrome::machines::EnterAction;
use crate::chrome::snapshot::ClientEndpointStatus;
use crate::config::{CustomCommandAction, CustomCommandKeybind};
use crate::operations::{Action, MachineOp};
use crate::popup_size::PopupSize;
use crossterm::event::KeyCode;
use ratatui::buffer::Buffer;
use ratatui::style::Modifier;

/// The open popup. It stays open under the login terminal, so closing that
/// returns here.
pub(super) struct MachinesPopup {
    /// Held by identity, so a changing list never moves the highlight.
    pub selected: ClientEndpointId,
}

/// The title the login terminal takes when `hc machine login` fails. The
/// core drops the exit code along with the terminal, so this is how the
/// client learns not to connect.
pub(super) const LOGIN_FAILED_TITLE: &str = "hc-tui: login failed";

/// The shell line of the login terminal. A failed login stays on screen
/// until Enter or `Ctrl+C`; `trap` keeps a `Ctrl+C` that interrupts the
/// login from closing it, and `stty`/`dd`
/// discard keys typed during the login, so an early Enter does not. `sh -c`
/// because the core's shell need not be POSIX.
pub(super) fn login_line(machine: &str) -> String {
    let script = format!(
        r#"trap : INT; hc machine login "$1" || {{ tty=$(stty -g 2>/dev/null) && {{ stty -icanon min 0 time 0; dd bs=4096 count=1; stty "$tty"; }} >/dev/null 2>&1; printf "\033]2;{LOGIN_FAILED_TITLE}\007\nLogin failed. Press Enter to close.\n"; read -r _; }}"#
    );
    format!(
        "sh -c '{script}' sh {}",
        super::creation::shell_quote(machine)
    )
}

/// A login terminal, from the request until it closes.
pub(super) struct Login {
    machine: String,
    /// `None` until `terminal.run` replies.
    terminal: Option<String>,
    /// A failed login does not connect when its terminal goes.
    failed: bool,
}

impl Login {
    pub(super) fn started(&self) -> bool {
        self.terminal.is_some()
    }
}

impl App {
    pub(super) fn open_machines(&mut self) {
        self.machines = Some(MachinesPopup {
            selected: ClientEndpointId::Local,
        });
        self.sched.mark_dirty(Instant::now());
    }

    fn move_machine_selection(&mut self, delta: isize) {
        let Some(popup) = self.machines.as_mut() else {
            return;
        };
        let endpoints = &self.projection.endpoints;
        let current = endpoints
            .iter()
            .position(|endpoint| endpoint.endpoint_id == popup.selected)
            .unwrap_or(0);
        let next = current
            .saturating_add_signed(delta)
            .min(endpoints.len().saturating_sub(1));
        if let Some(endpoint) = endpoints.get(next) {
            popup.selected = endpoint.endpoint_id.clone();
        }
    }

    /// True while hc-tui's own stream and rpc links to the core are up. When
    /// either is down the projection reads every remote as reconnecting or
    /// attention, so no remote's state says it needs a login.
    pub(super) fn core_link_online(&self) -> bool {
        use crate::project::cache::{rpc_offline, stream_offline};
        !stream_offline(&self.view) && !rpc_offline(&self.view)
    }

    /// What Enter does on `id`. Local, an online machine and any machine
    /// while the core link is down have nothing to do.
    fn machine_enter_action(&self, id: &ClientEndpointId) -> EnterAction {
        let ClientEndpointId::Remote(machine) = id else {
            return EnterAction::Nothing;
        };
        if !self.core_link_online() {
            return EnterAction::Nothing;
        }
        let down = self.projection.endpoints.iter().any(|endpoint| {
            &endpoint.endpoint_id == id && endpoint.status != ClientEndpointStatus::Online
        });
        if !down {
            return EnterAction::Nothing;
        }
        let via = self
            .view
            .machines
            .iter()
            .flatten()
            .any(|listed| &listed.name == machine && listed.via);
        if via {
            EnterAction::Connect
        } else {
            EnterAction::LogIn
        }
    }

    /// Log in or connect the highlighted machine.
    fn activate_machine(&mut self) {
        let selected = self.machines.as_ref().map(|popup| popup.selected.clone());
        if let Some(ClientEndpointId::Remote(machine)) = selected {
            self.reconnect_machine(machine);
        }
    }

    /// `Enter` on `machine` in the popup, which need not be open.
    pub(super) fn reconnect_machine(&mut self, machine: String) {
        match self.machine_enter_action(&ClientEndpointId::Remote(machine.clone())) {
            EnterAction::LogIn => self.open_machine_login(machine),
            EnterAction::Connect => self.connect_machine(machine),
            EnterAction::Nothing => {}
        }
    }

    fn connect_machine(&mut self, machine: String) {
        self.submit_action(Action::Machine(MachineOp::Connect { machine }));
    }

    /// A `machine = "local"` popup command: it runs on the core's machine,
    /// where `HC_SESSION` and `HC_SOCKET` already name the core's session.
    fn open_machine_login(&mut self, machine: String) {
        let command = CustomCommandKeybind {
            bindings: Default::default(),
            label: "machine login".into(),
            command: login_line(&machine),
            action: CustomCommandAction::Popup,
            description: None,
            // A wrapped URL copies with line breaks in it.
            width: Some(PopupSize::Percent(100)),
            height: Some(PopupSize::Percent(80)),
            persistent: false,
            local: true,
        };
        // Set first: it sizes the terminal the command asks for.
        self.machine_login = Some(Login {
            machine,
            terminal: None,
            failed: false,
        });
        let before = self.pending_actions;
        self.run_custom_command(&command);
        // Without a submitted request (a float run in flight, a link down)
        // no terminal will ever come for this login.
        if self.pending_actions == before {
            self.machine_login = None;
        }
    }

    /// A one-shot popup terminal was created: while a login waits for its
    /// terminal this is it, since a pending popup holds all input.
    pub(super) fn machine_login_started(&mut self, terminal: &str) {
        if let Some(login) = self.machine_login.as_mut() {
            login.terminal.get_or_insert_with(|| terminal.to_owned());
        }
    }

    /// Whether the one-shot popup being opened or shown is a login terminal.
    pub(super) fn shows_machine_login(&self) -> bool {
        self.machine_login
            .as_ref()
            .is_some_and(|login| match &login.terminal {
                None => true,
                Some(terminal) => self
                    .popup
                    .as_ref()
                    .is_some_and(|popup| &popup.terminal == terminal),
            })
    }

    fn login_on(&mut self, terminal: &str) -> Option<&mut Login> {
        self.machine_login
            .as_mut()
            .filter(|login| login.terminal.as_deref() == Some(terminal))
    }

    /// A login that marked its terminal as failed no longer connects when
    /// the terminal goes.
    pub(super) fn watch_machine_login(&mut self, terminal: &str) {
        let failed = self
            .view
            .inventory
            .get(terminal)
            .is_some_and(|term| term.title == LOGIN_FAILED_TITLE);
        if let Some(login) = self.login_on(terminal) {
            login.failed |= failed;
        }
    }

    /// A popup terminal's program exited: after a login, dial the machine.
    pub(super) fn machine_login_exited(&mut self, terminal: &str) {
        let Some(login) = self.login_on(terminal).filter(|login| !login.failed) else {
            return;
        };
        let machine = login.machine.clone();
        self.connect_machine(machine);
    }

    /// A popup terminal closed: forget its login.
    pub(super) fn machine_login_closed(&mut self, terminal: &str) {
        if self.login_on(terminal).is_some() {
            self.machine_login = None;
        }
    }

    /// Draws the open popup over a dimmed backdrop and records its row hit
    /// areas; true when it painted. It steps aside while its login terminal
    /// is up.
    pub(super) fn render_machines(&mut self, buf: &mut Buffer) -> bool {
        self.hit_map.machine_rows.clear();
        let Some(machines) = self.machines.as_ref().filter(|_| self.popup.is_none()) else {
            return false;
        };
        for cell in &mut buf.content {
            cell.modifier = Modifier::from_bits_truncate(cell.modifier.bits() & !0xf000);
        }
        crate::chrome::popup_frame::dim_backdrop(
            buf,
            &self.shell.palette,
            self.shell.popup_backdrop,
            None,
        );
        self.want_cursor.pos = None;
        self.want_cursor.anchor = None;
        let enter = self.machine_enter_action(&machines.selected);
        self.hit_map.machine_rows = crate::chrome::machines::render(
            buf,
            &self.projection.endpoints,
            &machines.selected,
            enter,
            &self.shell.palette,
            self.shell.popup_shadow,
        );
        true
    }

    /// Esc closes, Up/Down (and `k`/`j`) move, Enter activates, every
    /// other key is swallowed.
    pub(super) fn machines_key(&mut self, key: &TerminalKey) {
        match crate::input::terminal_key_of(key).code {
            KeyCode::Esc => self.machines = None,
            KeyCode::Up | KeyCode::Char('k') => self.move_machine_selection(-1),
            KeyCode::Down | KeyCode::Char('j') => self.move_machine_selection(1),
            KeyCode::Enter => self.activate_machine(),
            _ => {}
        }
        self.sched.mark_dirty(Instant::now());
    }

    /// A left press on a row highlights and activates it; every other
    /// mouse event is swallowed.
    pub(super) fn machines_mouse(&mut self, mouse: MouseInput) {
        if mouse.kind != MouseEventKind::Down(MouseButton::Left) {
            return;
        }
        let hit = self
            .hit_map
            .machine_rows
            .iter()
            .find(|(rect, _)| contains(*rect, (mouse.col, mouse.row)))
            .map(|(_, id)| id.clone());
        if let (Some(id), Some(popup)) = (hit, self.machines.as_mut()) {
            popup.selected = id;
            self.activate_machine();
        }
    }
}
