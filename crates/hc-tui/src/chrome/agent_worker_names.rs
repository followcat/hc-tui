//! A hidden worker's own name in its agent row. The worker has no tab or
//! pane of its own, so the workspace and tab of its row are its parent's:
//! the name goes in the one slot of the configured rows that would otherwise
//! describe the parent, and nowhere else.
use crate::config::AgentSidebarToken;

/// Where the configured rows put the worker's name, first match wins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Slot {
    /// The row has a `workspace` token, as the default rows do.
    Workspace,
    /// No `workspace` token, but a `pane` or a terminal title token.
    PaneAndTitles,
    /// Only an `agent` token.
    Agent,
}

/// What a worker's row overrides in the token values of an ordinary row.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct WorkerNaming<'a> {
    /// The value of the `workspace` token, in place of the parent's space.
    pub workspace: Option<&'a str>,
    /// The `tab` token is empty: the row's tab is the parent's.
    pub hide_tab: bool,
    /// The value of the `pane` and terminal title tokens.
    pub pane_and_titles: Option<&'a str>,
    /// The value of the `agent` token.
    pub agent: Option<&'a str>,
}

/// The slot the configured `rows` give a worker's name, reading each token
/// through `parts()` so a styled token counts. `None` when the rows hold
/// none of the three: the row shows no name.
fn slot(rows: &[Vec<AgentSidebarToken>]) -> Option<Slot> {
    let has = |wanted: &dyn Fn(&AgentSidebarToken) -> bool| {
        rows.iter().flatten().any(|token| wanted(token.parts().0))
    };
    if has(&|token| matches!(token, AgentSidebarToken::Workspace)) {
        Some(Slot::Workspace)
    } else if has(&|token| {
        matches!(
            token,
            AgentSidebarToken::Pane
                | AgentSidebarToken::TerminalTitle
                | AgentSidebarToken::TerminalTitleStripped
        )
    }) {
        Some(Slot::PaneAndTitles)
    } else if has(&|token| matches!(token, AgentSidebarToken::Agent)) {
        Some(Slot::Agent)
    } else {
        None
    }
}

/// The overrides for a hidden worker's row, given the configured `rows` for
/// its agent, its own `name` (`None` when it has none or an empty one) and
/// its `address`.
///
/// In the `workspace` slot an unnamed worker shows its address, so two of
/// them can be told apart. In the other slots only a real name overrides:
/// an unnamed worker keeps its reported and terminal titles, and its
/// address is never put in place of a title.
pub(super) fn worker_naming<'a>(
    rows: &[Vec<AgentSidebarToken>],
    name: Option<&'a str>,
    address: &'a str,
) -> WorkerNaming<'a> {
    let slot = slot(rows);
    WorkerNaming {
        workspace: (slot == Some(Slot::Workspace)).then_some(name.unwrap_or(address)),
        hide_tab: slot == Some(Slot::Workspace),
        pane_and_titles: name.filter(|_| slot == Some(Slot::PaneAndTitles)),
        agent: name.filter(|_| slot == Some(Slot::Agent)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::SidebarTokenStyle;

    fn styled(token: AgentSidebarToken) -> AgentSidebarToken {
        AgentSidebarToken::Styled {
            token: Box::new(token),
            style: SidebarTokenStyle::default(),
            rules: Vec::new(),
        }
    }

    #[test]
    fn the_first_slot_the_rows_hold_takes_the_name() {
        use AgentSidebarToken::*;
        let slots = |rows: Vec<Vec<AgentSidebarToken>>| slot(&rows);
        assert_eq!(
            slots(vec![vec![StateIcon, Workspace], vec![Pane, Agent]]),
            Some(Slot::Workspace)
        );
        assert_eq!(
            slots(vec![vec![StateIcon, TerminalTitleStripped], vec![Agent]]),
            Some(Slot::PaneAndTitles)
        );
        assert_eq!(
            slots(vec![vec![StateIcon, Pane]]),
            Some(Slot::PaneAndTitles)
        );
        assert_eq!(slots(vec![vec![StateIcon, Agent]]), Some(Slot::Agent));
        assert_eq!(slots(vec![vec![StateIcon, Tab, StateText]]), None);
        assert_eq!(
            slots(vec![vec![StateIcon, styled(Workspace)]]),
            Some(Slot::Workspace),
            "a styled token counts"
        );
    }

    #[test]
    fn an_unnamed_worker_shows_its_address_only_in_the_workspace_slot() {
        use AgentSidebarToken::*;
        let workspace = worker_naming(&[vec![Workspace, Tab]], None, "t5");
        assert_eq!(workspace.workspace, Some("t5"));
        assert!(workspace.hide_tab);
        let title = worker_naming(&[vec![TerminalTitle]], None, "t5");
        assert_eq!(title, WorkerNaming::default());
        let hidden = worker_naming(&[vec![Tab]], Some("task-1"), "t5");
        assert_eq!(hidden, WorkerNaming::default());
        let agent = worker_naming(&[vec![Agent]], None, "t5");
        assert_eq!(agent.agent, None);
        assert_eq!(
            worker_naming(&[vec![Agent]], Some("task-1"), "t5").agent,
            Some("task-1")
        );
    }
}
