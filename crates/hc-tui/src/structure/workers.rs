//! Worker placement: a terminal started from another terminal (a worker)
//! with no placement of its own gets no tab. It is recorded on its parent's
//! space, so the agents panel can nest its row under the parent's and open
//! it in a popup.
use super::{HiddenWorker, Space};
use hc_proto::terminal::Terminal;
use std::collections::{BTreeMap, BTreeSet};

/// Where each already-placed terminal lives: its space's index in the
/// `spaces` vector and the id of the tab that holds it (for a hidden worker,
/// its parent's tab).
pub(super) type Placed = BTreeMap<String, (usize, String)>;

/// The placements the app document made, before any fallback runs.
pub(super) fn placed_in_spaces(spaces: &[Space]) -> Placed {
    let mut placed = Placed::new();
    for (at, space) in spaces.iter().enumerate() {
        for tab in &space.tabs {
            for terminal in tab.root.terminals() {
                placed.insert(terminal, (at, tab.id.clone()));
            }
        }
    }
    placed
}

/// Apply the worker rule to one terminal of the fallback loop. Returns
/// `true` when the terminal was handled, so the caller skips its own
/// fallback placement.
///
/// - A finished worker with no `herdr.space` label is hidden outright.
/// - A live one whose parent is already placed is recorded on the parent's
///   space as a [`HiddenWorker`], and placed where its parent is so its own
///   workers chain.
/// - Anything else (no parent, a parent that is not placed) is not
///   handled and falls back like any other terminal.
pub(super) fn hide_worker(terminal: &Terminal, spaces: &mut [Space], placed: &mut Placed) -> bool {
    let Some(parent) = terminal.parent.as_deref() else {
        return false;
    };
    if terminal.labels.contains_key("herdr.space") {
        return false;
    }
    if terminal.state == "finished" {
        return true;
    }
    let Some((at, tab)) = placed.get(parent).cloned() else {
        return false;
    };
    spaces[at].workers.push(HiddenWorker {
        address: terminal.address.clone(),
        parent: parent.to_owned(),
    });
    placed.insert(terminal.address.clone(), (at, tab));
    true
}

pub(crate) fn is_orphan_agent(terminal: &Terminal) -> bool {
    terminal.parent.is_none()
        && !terminal.labels.contains_key("herdr.space")
        && terminal.is_live_reporter()
        && !terminal.argv.is_empty()
        && !is_interactive_shell(&terminal.argv)
}

fn is_interactive_shell(argv: &[String]) -> bool {
    let Some((program, args)) = argv.split_first() else {
        return false;
    };
    let name = program.rsplit('/').next().unwrap_or(program);
    matches!(
        name.trim_start_matches('-'),
        "sh" | "ash" | "bash" | "dash" | "fish" | "ksh" | "nu" | "zsh"
    ) && args.iter().all(|arg| {
        matches!(
            arg.as_str(),
            "-l" | "-i" | "-li" | "-il" | "--login" | "--interactive"
        )
    })
}

pub(super) fn orphans_last(rest: Vec<&Terminal>) -> Vec<&Terminal> {
    let mut below = BTreeSet::new();
    let (last, mut first): (Vec<_>, Vec<_>) = rest.into_iter().partition(|terminal| {
        let deferred = is_orphan_agent(terminal)
            || terminal
                .parent
                .as_deref()
                .is_some_and(|parent| below.contains(parent));
        if deferred {
            below.insert(terminal.address.as_str());
        }
        deferred
    });
    first.extend(last);
    first
}

pub(super) fn hide_orphan(terminal: &Terminal, spaces: &mut [Space], placed: &mut Placed) -> bool {
    if !is_orphan_agent(terminal) {
        return false;
    }
    let folder = crate::project::repository::folder(terminal);
    let Some(at) = spaces
        .iter()
        .position(|space| !space.tabs.is_empty() && space.folder == folder)
        .or_else(|| spaces.iter().position(|space| !space.tabs.is_empty()))
    else {
        return false;
    };
    let tab = &spaces[at].tabs[0];
    let Some(anchor) = tab.root.terminals().into_iter().next() else {
        return false;
    };
    placed.insert(terminal.address.clone(), (at, tab.id.clone()));
    spaces[at].workers.push(HiddenWorker {
        address: terminal.address.clone(),
        parent: anchor,
    });
    true
}

#[cfg(test)]
#[path = "orphans_tests.rs"]
mod orphans_tests;

#[cfg(test)]
#[path = "workers_tests.rs"]
mod tests;
