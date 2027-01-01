//! An unnamed space shows `~` in the home folder, as herdr's
//! `fallback_label_from_cwd` and the Herdr app's `folder_name` do. Each way
//! a folder becomes a space label has its own test here; the drawn sidebar
//! and new workspaces are in `app/mod_tests/home_space_label.rs`.
use super::repository::is_home;
use super::structure_tests::doc;
use super::*;
use crate::sidebar::fixture::{term, view};
use crate::structure::{Adoption, Document};
use hc_proto::terminal::Foreground;
use serde_json::json;

const SPACE: &str = "0123456789abcdef0123456789abcdef";
const TAB: &str = "fedcba9876543210fedcba9876543210";

fn home() -> String {
    let home = std::env::var("HOME").expect("HOME is set");
    home.trim_end_matches('/').to_owned()
}

/// The home folder's own name, which must never stand in for `~`.
fn home_name() -> String {
    home().rsplit('/').next().unwrap().to_owned()
}

fn label(v: &View) -> (String, bool) {
    let workspace = &project(v, Some("t1")).snapshot.workspaces[0];
    (workspace.label.clone(), workspace.custom_label)
}

fn automatic(label: &str) -> (String, bool) {
    (label.to_owned(), false)
}

/// A shell started in `cwd` that works in `live` now, when given.
fn shell(cwd: &str, live: Option<&str>) -> Terminal {
    let mut shell = term("t1");
    shell.cwd = cwd.into();
    shell.foreground = live.map(|cwd| Foreground {
        pid: 200,
        name: "zsh".into(),
        argv: vec!["-zsh".into()],
        cwd: cwd.into(),
    });
    shell
}

/// `shell` in a workspace hc-tui created and recorded under `name`.
fn created(mut shell: Terminal, name: &str, custom_label: bool) -> View {
    shell.labels.insert("herdr.space".into(), SPACE.into());
    shell.labels.insert("herdr.tab".into(), TAB.into());
    let mut v = view(vec![shell], vec![]);
    let mut own = Document::default();
    own.adoptions.insert(
        layout_key(None, &format!("space:{}:{SPACE}", SPACE.len())),
        Adoption {
            space: SPACE.into(),
            name: name.into(),
            custom_label,
            ..Default::default()
        },
    );
    doc(&mut v, "hc-tui", None, serde_json::to_value(own).unwrap());
    v
}

/// `shell` in a Herdr-app space saved with `name` and `folder`.
fn app_space(shell: Terminal, name: &str, folder: &str) -> View {
    let mut v = view(vec![shell], vec![]);
    doc(
        &mut v,
        "herdr-app",
        None,
        json!({"spaces":[{"id":"s1","name":name,"folder":folder,"tabs":[
            {"id":"tab1","name":"","root":{"type":"block","content":{"terminal":"t1"}}}]}]}),
    );
    v
}

#[test]
fn only_the_home_folder_itself_is_home() {
    let home = home();
    assert!(is_home(&home));
    assert!(is_home(&format!("{home}/")));
    let parent = home.rsplit_once('/').unwrap().0;
    for other in [
        "",
        "/",
        "///",
        parent,
        &format!("{home}/site"),
        &format!("{home}-old"),
        &format!("/srv{home}"),
        &home_name(),
        "~",
    ] {
        assert!(!is_home(other), "{other:?}");
    }
}

#[test]
fn a_created_workspace_shows_a_tilde_while_its_terminal_works_in_home() {
    let home = home();
    for live in [home.clone(), format!("{home}/")] {
        let v = created(shell("/srv/acme-shop", Some(&live)), "acme-shop", false);
        assert_eq!(label(&v), automatic("~"), "{live:?}");
    }
}

#[test]
fn a_created_workspace_follows_its_terminal_out_of_home_and_back() {
    let home = home();
    let site = format!("{home}/site");
    for (live, expected) in [(&home, "~"), (&site, "site"), (&home, "~")] {
        let v = created(shell(&home, Some(live)), "~", false);
        assert_eq!(label(&v), automatic(expected), "{live:?}");
    }
}

#[test]
fn a_created_workspace_without_a_live_folder_uses_its_shells_home_folder() {
    let home = home();
    for live in [None, Some("")] {
        let v = created(shell(&home, live), "acme-shop", false);
        assert_eq!(label(&v), automatic("~"), "{live:?}");
    }
}

#[test]
fn a_space_known_only_by_an_opaque_id_shows_a_tilde_in_home() {
    let mut shell = shell(&home(), None);
    shell.labels.insert("herdr.space".into(), SPACE.into());
    shell.labels.insert("herdr.tab".into(), TAB.into());
    assert_eq!(label(&view(vec![shell], vec![])), automatic("~"));
}

#[test]
fn an_untagged_terminal_in_home_shows_a_tilde() {
    let home = home();
    for cwd in [home.clone(), format!("{home}/")] {
        let v = view(vec![shell(&cwd, None)], vec![]);
        assert_eq!(label(&v), automatic("~"), "{cwd:?}");
    }
}

#[test]
fn an_untagged_terminal_in_home_keeps_its_folder_as_its_identity() {
    // Only the label changes: a layout stored under the folder still applies.
    let home = home();
    let (key, label) = space_of(&shell(&home, None));
    assert_eq!(key, format!("cwd:{}:{home}", home.len()));
    assert_eq!(label, "~");
}

#[test]
fn an_unnamed_app_space_shows_a_tilde_while_its_terminal_works_in_home() {
    let v = app_space(shell("/srv/acme-shop", Some(&home())), "", "/srv/acme-shop");
    assert_eq!(label(&v), automatic("~"));
}

#[test]
fn an_unnamed_app_space_saved_in_home_shows_a_tilde_without_a_live_folder() {
    let home = home();
    for folder in [home.clone(), format!("{home}/")] {
        let v = app_space(shell("", None), "", &folder);
        assert_eq!(label(&v), automatic("~"), "{folder:?}");
    }
}

#[test]
fn a_chosen_name_wins_over_the_tilde() {
    let home = home();
    // Also when the chosen name is the home folder's own.
    for name in ["acme-shop".to_owned(), home_name()] {
        let chosen = (name.clone(), true);
        let v = created(shell(&home, Some(&home)), &name, true);
        assert_eq!(label(&v), chosen);
        let v = app_space(shell(&home, Some(&home)), &name, &home);
        assert_eq!(label(&v), chosen);
    }
}

#[test]
fn another_folder_with_the_home_folders_name_keeps_that_name() {
    let name = home_name();
    let elsewhere = format!("/srv/{name}");
    let untagged = view(vec![shell(&elsewhere, None)], vec![]);
    assert_eq!(label(&untagged), automatic(&name));
    let v = created(shell(&home(), Some(&elsewhere)), "~", false);
    assert_eq!(label(&v), automatic(&name));
    let v = app_space(shell("", None), "", &elsewhere);
    assert_eq!(label(&v), automatic(&name));
}
