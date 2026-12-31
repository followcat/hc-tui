//! Custom sidebar tokens (`$name`) from terminal labels: `hc label t1
//! tag=review` fills `$tag`. herdr fills them from pane and workspace
//! metadata; on `hc`, labels are the free-form values a user or a script
//! sets on a terminal.
use std::collections::BTreeMap;

use hc_proto::terminal::Terminal;

use crate::sidebar::clean_status_message;

/// The tokens of `term`'s own row. Label values are outside text, so each is
/// reduced to one plain line; one with nothing visible sets no token.
pub(super) fn agent_tokens(term: &Terminal) -> Vec<(String, String)> {
    term.labels
        .iter()
        .filter_map(|(name, value)| Some((name.clone(), clean_status_message(value)?)))
        .collect()
}

/// The tokens of a workspace row. `hc` labels terminals, not workspaces, so
/// each token comes from the `selected` member if it has one, else from the
/// first of `members` that does.
pub(super) fn workspace_tokens(
    members: &[String],
    selected: Option<&str>,
    term_by_id: &BTreeMap<&str, &Terminal>,
) -> Vec<(String, String)> {
    let selected = members.iter().filter(|id| selected == Some(id.as_str()));
    let mut tokens = BTreeMap::new();
    for term in selected
        .chain(members)
        .filter_map(|id| term_by_id.get(id.as_str()))
    {
        for (name, value) in agent_tokens(term) {
            tokens.entry(name).or_insert(value);
        }
    }
    tokens.into_iter().collect()
}
