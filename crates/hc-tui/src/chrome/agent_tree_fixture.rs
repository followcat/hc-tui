//! Test fixture for the nested agents panel: the parent `plan` with workers
//! `task-1` (which has `task-1a`), `task-2` and `helper`, and a renderer that
//! reads the cells a row draws.
use super::agents::AgentRow;
use crate::chrome::ClientShellConfig;
use crate::config::{AgentPanelSortConfig, AgentSidebarToken};
use crate::sidebar::fixture::{agent, term};
use crate::structure::ReadOptions;
use hc_proto::terminal::Terminal;
use ratatui::{buffer::Buffer, layout::Rect};

pub(crate) const NEST: ReadOptions = ReadOptions { nest_workers: true };

/// A worker of `parent`, in creation order `created_ms`, reporting `word`
/// as program `app`, or with no reporter when `word` is `None`.
pub(crate) fn worker(
    (address, name): (&str, &str),
    parent: &str,
    word: Option<&str>,
    app: &str,
    created_ms: u64,
) -> Terminal {
    let mut worker = match word {
        Some(word) => agent(address, word),
        None => term(address),
    };
    if let Some(status) = worker.status.as_mut() {
        status.app = app.into();
    }
    worker.name = Some(name.into());
    worker.parent = Some(parent.into());
    worker.created_ms = created_ms;
    worker
}

/// `plan` (`t1`, working, in space `acme-shop`) with `task-1` (`t2`,
/// working) holding `task-1a` (`t3`, blocked), then `task-2` (`t4`, done)
/// and `helper` (`t5`, no reporter), in creation order.
pub(crate) fn plan_terminals() -> Vec<Terminal> {
    let mut plan = agent("t1", "working");
    plan.status.as_mut().expect("reporter").app = "claude".into();
    plan.name = Some("plan".into());
    plan.labels.insert("herdr.space".into(), "acme-shop".into());
    vec![
        plan,
        worker(("t2", "task-1"), "t1", Some("working"), "codex", 1),
        worker(("t3", "task-1a"), "t2", Some("blocked"), "codex", 2),
        worker(("t4", "task-2"), "t1", Some("done"), "codex", 3),
        worker(("t5", "helper"), "t1", None, "", 4),
    ]
}

/// The shell config with worker nesting on, sorted as asked.
pub(crate) fn config(sort: AgentPanelSortConfig, headers: bool) -> ClientShellConfig {
    let mut shell = ClientShellConfig::from_config(
        &crate::config::Config::default(),
        None,
        None,
        std::path::PathBuf::new(),
    );
    shell.agent_panel_sort = sort;
    shell.agent_panel_space_headers = headers;
    shell.nest_worker_terminals = true;
    shell
}

/// `config` with the agent rows replaced by one row of `tokens`.
pub(crate) fn config_with_row(
    sort: AgentPanelSortConfig,
    headers: bool,
    tokens: Vec<AgentSidebarToken>,
) -> ClientShellConfig {
    let mut shell = config(sort, headers);
    shell.agents.rows = vec![tokens];
    shell
}

/// The lines `row` draws in a `width`-wide panel, trailing blanks cut.
pub(crate) fn lines(row: &AgentRow, shell: &ClientShellConfig, width: u16) -> Vec<String> {
    let height = row.rows.len().max(1) as u16;
    let mut buffer = Buffer::empty(Rect::new(0, 0, width, height));
    super::agents::render_agent_row(&mut buffer, Rect::new(0, 0, width, height), row, shell);
    (0..height)
        .map(|y| {
            (0..width)
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>()
                .trim_end()
                .to_owned()
        })
        .collect()
}
