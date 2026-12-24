//! The stored workspace order in the projection.
use super::structure_tests::doc;
use super::*;
use crate::chrome::snapshot::ClientEndpointId;
use crate::sidebar::fixture::{machine, term, view};
use serde_json::json;

fn spaced(address: &str, space: &str) -> Terminal {
    let mut terminal = term(address);
    terminal.labels.insert("herdr.space".into(), space.into());
    terminal
}

/// The labels of `endpoint`'s workspaces with their numbers.
fn shown(projection: &Projection, endpoint: &ClientEndpointId) -> Vec<(usize, String)> {
    let endpoint = projection
        .endpoints
        .iter()
        .find(|e| &e.endpoint_id == endpoint)
        .unwrap();
    let snapshot = endpoint.snapshot.as_deref().unwrap();
    let spaces = snapshot.workspaces.iter();
    spaces.map(|w| (w.number, w.label.clone())).collect()
}

fn numbered(labels: &[&str]) -> Vec<(usize, String)> {
    (1..)
        .zip(labels.iter().map(|label| (*label).to_owned()))
        .collect()
}

#[test]
fn the_stored_order_numbers_each_machine_and_unlisted_workspaces_follow() {
    let terms = ["one", "two", "three"].into_iter().enumerate();
    let mut all = Vec::new();
    for (index, space) in terms {
        all.push(spaced(&format!("t{index}"), space));
        all.push(spaced(&format!("host-a/t{index}"), space));
    }
    let mut v = view(all, vec![machine("host-a", "connected")]);
    let remote = ClientEndpointId::Remote("host-a".into());
    let before = project(&v, Some("t0"));
    assert_eq!(
        shown(&before, &ClientEndpointId::Local),
        numbered(&["one", "two", "three"])
    );
    doc(
        &mut v,
        "hc-tui",
        None,
        json!({"schema":1,"spaces":{
            "":["space:5:three","space:4:gone","space:3:one"],
            "host-a":["space:3:two"],
        }}),
    );
    let after = project(&v, Some("t0"));
    assert_eq!(
        shown(&after, &ClientEndpointId::Local),
        numbered(&["three", "one", "two"])
    );
    assert_eq!(shown(&after, &remote), numbered(&["two", "one", "three"]));
}

#[test]
fn the_stored_order_wins_over_the_apps_order() {
    let mut v = view(vec![term("t1"), term("t2")], vec![]);
    let space = |id: &str, terminal: &str| {
        json!({"id":id,"name":id,"folder":"/work","tabs":[
            {"id":format!("{id}-tab"),"name":"task","root":{"type":"block","content":{"terminal":terminal}}}
        ]})
    };
    let app = json!({"spaces":[space("first", "t1"), space("second", "t2")]});
    doc(&mut v, "herdr-app", None, app);
    let app_order = project(&v, Some("t1")).snapshot;
    let ids: Vec<_> = app_order
        .workspaces
        .iter()
        .map(|w| w.workspace_id.clone())
        .collect();
    let stored = json!({"schema":1,"spaces":{"":[ids[1], ids[0]]}});
    doc(&mut v, "hc-tui", None, stored);
    let own_order = project(&v, Some("t1"));
    assert_eq!(
        shown(&own_order, &ClientEndpointId::Local),
        numbered(&["second", "first"])
    );
}
