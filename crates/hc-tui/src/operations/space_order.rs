//! The workspace order a machine's sidebar shows: hc-tui's own override, kept
//! in the shared layout document beside the tab order.
use super::edit::{local_key, split_key};
use super::{Document, rebase::canonical, tab_key};

/// "Put these workspaces in front of those", so a retry on a newer document
/// keeps what another client reordered meanwhile.
#[derive(Debug, Clone)]
pub struct SpaceMove {
    pub machine: Option<String>,
    /// The dragged workspace, or a repository with all its worktrees.
    pub moved: Vec<String>,
    /// Everything it lands in front of; empty for the end of the list.
    pub before: Vec<String>,
    /// The machine's workspaces in their current order.
    pub known: Vec<String>,
}

impl SpaceMove {
    pub fn apply(&self, document: &mut Document) {
        let machine = self.machine.as_deref();
        let mut order = document
            .spaces
            .remove(machine.unwrap_or_default())
            .unwrap_or_default();
        // An unknown workspace may be one another client has just created; its
        // stored tabs tell it from a closed one.
        order.retain(|id| {
            let tabs = format!("{}/", tab_key(machine, id));
            self.known.contains(id)
                || document
                    .tabs
                    .iter()
                    .any(|(key, tab)| key.starts_with(&tabs) && tab.root.is_some())
        });
        for id in &self.known {
            if !order.contains(id) {
                order.push(id.clone());
            }
        }
        let moved = with_adopted(document, machine, &self.moved)
            .into_iter()
            .filter(|id| order.contains(id))
            .collect::<Vec<_>>();
        order.retain(|id| !moved.contains(id));
        let at = order
            .iter()
            .position(|id| self.before.contains(id))
            .unwrap_or(order.len());
        order.splice(at..at, moved);
        document
            .spaces
            .insert(machine.unwrap_or_default().to_owned(), order);
    }
}

/// A folder workspace that got its stable identity since the drag began is
/// listed under both ids; they move together.
fn with_adopted(document: &Document, machine: Option<&str>, ids: &[String]) -> Vec<String> {
    let mut all = Vec::new();
    for id in ids {
        let (_, adopted) = canonical(document, "", &tab_key(machine, id));
        for id in [id.as_str(), local_key(&adopted).unwrap_or(id)] {
            if !all.iter().any(|known| known == id) {
                all.push(id.to_owned());
            }
        }
    }
    all
}

/// Give a workspace that changes identity the place its old key holds. The old
/// one stays until the next move: its terminals may not carry the new label.
pub(super) fn migrate(document: &mut Document, old: &str, new: &str) {
    if let Some((machine, old)) = split_key(old)
        && let Some(new) = local_key(new)
        && let Some(order) = document.spaces.get_mut(machine)
        && !order.iter().any(|id| id == new)
        && let Some(at) = order.iter().position(|id| id == old)
    {
        order.insert(at + 1, new.to_owned());
    }
}

#[cfg(test)]
#[path = "space_order_tests.rs"]
mod tests;
