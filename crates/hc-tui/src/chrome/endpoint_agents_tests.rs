//! Space headers in the grouped agents panel across machines.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use crate::chrome::agent_folds::AgentFolds;
use crate::chrome::snapshot::{ClientEndpointId, ClientShellEndpoint};
use crate::config::AgentPanelSortConfig;
use crate::project::project;
use crate::sidebar::fixture::{agent, machine, view};

/// No space is folded.
fn no_folds() -> AgentFolds<'static> {
    static LOCAL: LazyLock<HashSet<String>> = LazyLock::new(HashSet::new);
    static REMOTE: LazyLock<HashMap<ClientEndpointId, HashSet<String>>> =
        LazyLock::new(HashMap::new);
    AgentFolds {
        local: &LOCAL,
        remote: &REMOTE,
    }
}

fn shell(sort: AgentPanelSortConfig, space_headers: bool) -> crate::chrome::ClientShellConfig {
    let mut shell = crate::chrome::ClientShellConfig::from_config(
        &crate::config::Config::default(),
        None,
        None,
        std::path::PathBuf::new(),
    );
    shell.agent_panel_sort = sort;
    shell.agent_panel_space_headers = space_headers;
    shell
}

fn spaced(address: &str, word: &str, space: &str) -> hc_proto::terminal::Terminal {
    let mut agent = agent(address, word);
    agent.labels.insert("herdr.space".into(), space.into());
    agent
}

/// Local `dotfiles` (t1, t2), host-a `dotfiles` (t3) and `proj` (t4),
/// host-b `proj` (t5): each machine boundary falls between two spaces
/// of the same name, so only the machine tells the groups apart.
fn three_machines() -> Vec<ClientShellEndpoint> {
    let terms = vec![
        spaced("t1", "idle", "dotfiles"),
        spaced("t2", "working", "dotfiles"),
        spaced("host-a/t3", "blocked", "dotfiles"),
        spaced("host-a/t4", "idle", "proj"),
        spaced("host-b/t5", "idle", "proj"),
    ];
    let machines = vec![
        machine("host-a", "connected"),
        machine("host-b", "connected"),
    ];
    project(&view(terms, machines), Some("t1")).endpoints
}

fn panel(
    endpoints: &[ClientShellEndpoint],
    agent_view_label: Option<&str>,
    shell: &crate::chrome::ClientShellConfig,
) -> Vec<String> {
    panel_with(endpoints, agent_view_label, shell, no_folds())
}

fn panel_with(
    endpoints: &[ClientShellEndpoint],
    agent_view_label: Option<&str>,
    shell: &crate::chrome::ClientShellConfig,
    folds: AgentFolds<'_>,
) -> Vec<String> {
    super::panel_entries(
        endpoints,
        &ClientEndpointId::Local,
        agent_view_label,
        shell,
        folds,
    )
    .into_iter()
    .map(|entry| match entry {
        super::PanelEntry::Space { label, gap, .. } => {
            format!("{}[{label}]", if gap { "~" } else { "" })
        }
        super::PanelEntry::Agent(row) => row.agent.pane_id,
    })
    .collect()
}

#[test]
fn space_headers_head_each_machines_space_without_naming_the_machine() {
    assert_eq!(
        panel(
            &three_machines(),
            None,
            &shell(AgentPanelSortConfig::Spaces, true)
        ),
        [
            "[dotfiles]",
            "t1",
            "t2",
            "~[dotfiles]",
            "host-a/t3",
            "~[proj]",
            "host-a/t4",
            "~[proj]",
            "host-b/t5",
        ]
    );
}

#[test]
fn multi_machine_panel_has_no_headers_unless_asked() {
    assert_eq!(
        panel(
            &three_machines(),
            None,
            &shell(AgentPanelSortConfig::Spaces, false)
        ),
        ["t1", "t2", "host-a/t3", "host-a/t4", "host-b/t5"]
    );
}

#[test]
fn multi_machine_priority_panel_stays_flat_with_space_headers_on() {
    let rows = panel(
        &three_machines(),
        None,
        &shell(AgentPanelSortConfig::Priority, true),
    );
    assert_eq!(rows.len(), 5);
    assert!(rows.iter().all(|row| !row.contains('[')), "{rows:?}");
}

#[test]
fn multi_machine_agent_view_stays_flat_with_space_headers_on() {
    assert_eq!(
        panel(
            &three_machines(),
            Some("blocked"),
            &shell(AgentPanelSortConfig::Spaces, true)
        ),
        ["t1", "t2", "host-a/t3", "host-a/t4", "host-b/t5"]
    );
}

#[test]
fn agent_entry_index_counts_the_space_headers_above_it() {
    let endpoints = three_machines();
    let index = |space_headers: bool| {
        super::agent_entry_index(
            &endpoints,
            &ClientEndpointId::Local,
            None,
            &shell(AgentPanelSortConfig::Spaces, space_headers),
            no_folds(),
            &ClientEndpointId::Remote("host-b".into()),
            "host-b/t5",
        )
    };
    assert_eq!(index(true), Some(8));
    assert_eq!(index(false), Some(4));
    assert_eq!(
        super::agent_entry_index(
            &endpoints,
            &ClientEndpointId::Local,
            None,
            &shell(AgentPanelSortConfig::Spaces, true),
            no_folds(),
            &ClientEndpointId::Remote("host-a".into()),
            "host-b/t5",
        ),
        None,
        "an agent is matched on its machine as well as its pane"
    );
}

/// The workspace id of `label` on the machine `endpoint_id` names.
fn space_of(
    endpoints: &[ClientShellEndpoint],
    endpoint_id: &ClientEndpointId,
    label: &str,
) -> String {
    endpoints
        .iter()
        .find(|endpoint| &endpoint.endpoint_id == endpoint_id)
        .and_then(|endpoint| endpoint.snapshot.as_deref())
        .and_then(|snapshot| snapshot.workspaces.iter().find(|w| w.label == label))
        .unwrap_or_else(|| panic!("no space {label}"))
        .workspace_id
        .clone()
}

#[test]
fn a_folded_remote_space_keeps_its_header_and_leaves_the_same_named_local_space_open() {
    let endpoints = three_machines();
    let shell = shell(AgentPanelSortConfig::Spaces, true);
    let host_a = ClientEndpointId::Remote("host-a".into());
    let local = HashSet::new();
    let remote = HashMap::from([(
        host_a.clone(),
        HashSet::from([space_of(&endpoints, &host_a, "dotfiles")]),
    )]);
    let folds = AgentFolds {
        local: &local,
        remote: &remote,
    };
    assert_eq!(
        panel_with(&endpoints, None, &shell, folds),
        [
            "[dotfiles]",
            "t1",
            "t2",
            "~[dotfiles]",
            "~[proj]",
            "host-a/t4",
            "~[proj]",
            "host-b/t5",
        ],
        "host-a's dotfiles keeps only its header; the local dotfiles and host-b's proj stay open"
    );
}

#[test]
fn a_fold_on_one_machine_never_folds_the_same_space_id_on_another() {
    let endpoints = three_machines();
    let shell = shell(AgentPanelSortConfig::Spaces, true);
    let host_b = ClientEndpointId::Remote("host-b".into());
    let local = HashSet::new();
    let remote = HashMap::from([(
        host_b.clone(),
        HashSet::from([space_of(&endpoints, &host_b, "proj")]),
    )]);
    let folds = AgentFolds {
        local: &local,
        remote: &remote,
    };
    let rows = panel_with(&endpoints, None, &shell, folds);
    assert!(rows.contains(&"host-a/t4".to_owned()), "{rows:?}");
    assert!(!rows.contains(&"host-b/t5".to_owned()), "{rows:?}");
}

#[test]
fn workers_nest_under_their_own_machines_parent_and_never_across_machines() {
    let worker = |address: &str, parent: &str, created_ms: u64| {
        let mut worker = agent(address, "idle");
        worker.parent = Some(parent.into());
        worker.created_ms = created_ms;
        worker
    };
    let terms = vec![
        spaced("t1", "idle", "S"),
        worker("t2", "t1", 1),
        spaced("host-a/t3", "idle", "S"),
        worker("host-a/t4", "host-a/t3", 1),
        // Its parent lives on another machine: flat, in a space of its own.
        worker("host-a/t9", "t1", 2),
    ];
    let machines = vec![machine("host-a", "connected")];
    let nest = crate::structure::ReadOptions { nest_workers: true };
    let endpoints =
        crate::project::project_with_options(&view(terms, machines), Some("t1"), nest).endpoints;
    let mut shell = shell(AgentPanelSortConfig::Spaces, true);
    shell.nest_worker_terminals = true;
    let depths = |shell: &crate::chrome::ClientShellConfig| {
        super::panel_entries(
            &endpoints,
            &ClientEndpointId::Local,
            None,
            shell,
            no_folds(),
        )
        .into_iter()
        .map(|entry| match entry {
            super::PanelEntry::Space { label, gap, .. } => {
                format!("{}[{label}]", if gap { "~" } else { "" })
            }
            super::PanelEntry::Agent(row) => {
                format!("{} d{}", row.agent.pane_id, row.agent.depth())
            }
        })
        .collect::<Vec<_>>()
    };
    assert_eq!(
        depths(&shell),
        [
            "[S]",
            "t1 d0",
            "t2 d1",
            "~[S]",
            "host-a/t3 d0",
            "host-a/t4 d1",
            "~[proj]",
            "host-a/t9 d0",
        ]
    );
    shell.nest_worker_terminals = false;
    assert!(
        depths(&shell)
            .iter()
            .all(|row| row.starts_with('~') || row.starts_with('[') || row.ends_with("d0"))
    );
}

#[test]
fn the_multi_machine_panel_reads_a_workers_own_name_in_every_panel_mode() {
    use crate::chrome::agent_tree_fixture::{NEST, config, lines, plan_terminals};
    let endpoints = crate::project::project_with_options(
        &view(plan_terminals(), vec![machine("host-a", "connected")]),
        Some("t1"),
        NEST,
    )
    .endpoints;
    for (sort, headers, nested) in [
        (AgentPanelSortConfig::Spaces, true, true),
        (AgentPanelSortConfig::Spaces, false, true),
        (AgentPanelSortConfig::Priority, true, false),
    ] {
        let shell = config(sort, headers);
        let entries = super::panel_entries(
            &endpoints,
            &ClientEndpointId::Local,
            None,
            &shell,
            no_folds(),
        );
        let rows = entries
            .iter()
            .filter_map(|entry| match entry {
                super::PanelEntry::Agent(row) => Some(&row.agent),
                super::PanelEntry::Space { .. } => None,
            })
            .collect::<Vec<_>>();
        for (pane, name) in [("t2", "task-1"), ("t3", "task-1a"), ("t4", "task-2")] {
            let row = rows.iter().find(|row| row.pane_id == pane).expect("row");
            let first = lines(row, &shell, 40).remove(0);
            assert!(first.ends_with(name), "{sort:?} {headers}: {first:?}");
            assert_eq!(row.depth() > 0, nested, "{sort:?} {headers} {pane}");
        }
        let helper = rows.iter().find(|row| row.pane_id == "t5").expect("row");
        let helper = lines(helper, &shell, 40);
        assert_eq!(helper.len(), 1, "{helper:?}");
        assert_eq!(helper[0].matches("helper").count(), 1, "{helper:?}");
    }
}

#[test]
fn the_multi_machine_panel_draws_the_same_connectors() {
    use crate::chrome::agent_tree_fixture::{NEST, config, lines, plan_terminals};
    let endpoints = crate::project::project_with_options(
        &view(plan_terminals(), vec![machine("host-a", "connected")]),
        Some("t1"),
        NEST,
    )
    .endpoints;
    let shell = config(AgentPanelSortConfig::Spaces, true);
    let drawn = super::panel_entries(
        &endpoints,
        &ClientEndpointId::Local,
        None,
        &shell,
        no_folds(),
    )
    .into_iter()
    .filter_map(|entry| match entry {
        super::PanelEntry::Agent(row) => {
            Some((row.agent.pane_id.clone(), lines(&row.agent, &shell, 40)))
        }
        super::PanelEntry::Space { .. } => None,
    })
    .collect::<Vec<_>>();
    let head = |pane: &str, n: usize| {
        let (_, lines) = drawn.iter().find(|(id, _)| id == pane).expect("row");
        lines[0].chars().take(n).collect::<String>()
    };
    assert_eq!(head("t2", 3), " ├ ");
    assert_eq!(head("t3", 4), " │ └");
    assert_eq!(head("t4", 3), " ├ ");
    assert_eq!(head("t5", 3), " └ ");
    let second = |pane: &str| drawn.iter().find(|(id, _)| id == pane).expect("row").1[1].clone();
    assert_eq!(second("t2"), " │   codex");
    assert_eq!(second("t3"), " │     codex");
}
