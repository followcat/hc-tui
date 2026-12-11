//! hc-tui only: what a machine's badge says beyond the reference endpoint
//! state that [`super::local_status`] and [`super::remote_status`] pick.
use super::local_status;
use crate::chrome::snapshot::{ClientEndpointStatus, EndpointDetail};
use crate::sidebar::clean;
use hc_proto::watch::{Link, View};

/// The retry the local machine is on while it reconnects, when the link
/// says. `machine.list` carries no such count for remote machines.
pub(super) fn local_detail(view: &View) -> Option<EndpointDetail> {
    if local_status(view) != ClientEndpointStatus::Reconnecting {
        return None;
    }
    match &view.link {
        Link::Connecting { attempt } | Link::Offline { attempt, .. } if *attempt > 0 => {
            Some(EndpointDetail::Attempt(*attempt))
        }
        _ => None,
    }
}

/// What a `machine.list` state adds to [`remote_status`]: only a login
/// needs the user; every other down state is shown under its own word.
pub(super) fn remote_detail(state: &str) -> Option<EndpointDetail> {
    match state {
        "connected" | "connecting" => None,
        "needs_login" => Some(EndpointDetail::NeedsLogin),
        other => Some(EndpointDetail::Down(clean(&other.replace('_', " ")))),
    }
}
