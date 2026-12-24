//! hc-tui only: adds the `status_message` token to the default agent rows so
//! each agent's reported status message shows out of the box without modifying
//! user-customized `[ui.sidebar.agents]` templates.

use super::{AgentSidebarToken, AgentsSidebarConfig};

impl AgentsSidebarConfig {
    /// Appends `status_message` after the app name whenever `rows` are still
    /// the defaults, matching `rows = [["state_icon", "machine", "workspace",
    /// "tab"], ["agent", "status_message"]]`. Custom `rows` and `rows_by_agent`
    /// are left untouched.
    pub fn with_default_status_message(&self) -> Self {
        let mut config = self.clone();
        if config.rows == Self::default().rows {
            let tokens = config.rows.last_mut().expect("the default rows have lines");
            tokens.push(AgentSidebarToken::StatusMessage);
        }
        config
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(text: &str) -> AgentsSidebarConfig {
        toml::from_str(text).unwrap()
    }

    #[test]
    fn default_status_message_extends_only_the_default_rows() {
        let default = AgentsSidebarConfig::default();
        let extended = default.with_default_status_message();
        assert_eq!(extended.rows[0], default.rows[0]);
        assert_eq!(
            extended.rows[1],
            [AgentSidebarToken::Agent, AgentSidebarToken::StatusMessage]
        );
        assert_eq!(extended.rows_by_agent, default.rows_by_agent);
    }

    #[test]
    fn custom_rows_and_rows_by_agent_are_never_touched() {
        let custom = parsed("rows = [['state_icon', 'agent']]\n");
        assert_eq!(custom.with_default_status_message(), custom);
        let per_agent = parsed("[rows_by_agent]\nclaude = [['agent']]\n");
        let extended = per_agent.with_default_status_message();
        assert_eq!(extended.rows_by_agent, per_agent.rows_by_agent);
        assert_ne!(
            extended.rows, per_agent.rows,
            "the default rows still extend"
        );
    }
}
