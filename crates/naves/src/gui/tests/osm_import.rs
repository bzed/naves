// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The Import OSM data button of the settings and of the build panel.

use egui_kittest::kittest::Queryable;

use super::*;

/// The project with an OSM extract listed but no copy made yet.
fn without_copy(root: &Path) -> PathBuf {
    let dir = project(root);
    std::fs::create_dir_all(dir.join("osm")).unwrap();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/osm/koenigssee_roads.osm.pbf");
    std::fs::copy(fixture, dir.join("osm/roads.osm.pbf")).unwrap();
    let mut p = Project::load(&dir).unwrap();
    p.sources.osm = vec!["osm/roads.osm.pbf".into()];
    p.save(&dir).unwrap();
    dir
}

fn buttons(h: &Harness<'_, NavesApp>, label: &str) -> usize {
    h.query_all_by_label(label).count()
}

#[test]
fn the_settings_have_a_button_that_starts_an_import() {
    let root = tempfile::tempdir().unwrap();
    let dir = without_copy(root.path());
    let mut h = state_harness(app(root.path(), &dir));
    h.run_steps(4);
    h.get_by_label("Import OSM data").click();
    h.run_steps(2);
    step_until(&mut h, |h| {
        !h.state().osm_import_running() && h.state().osm.status.is_some()
    });
    let (failed, text) = h.state().osm.status.clone().unwrap();
    assert!(!failed, "{text}");
    assert!(text.starts_with("Imported "), "{text}");
    assert!(dir.join("osm/copy.osm.pbf").is_file());
    assert!(dir.join("osm/copy.toml").is_file());
    assert!(log_text(h.state()).contains("Imported "));
    // the map data is read again from the new copy
    step_until(&mut h, |h| h.state().edit.session().is_some());
    let session = h.state().edit.session().unwrap();
    assert!(session.source.extract.ways.len() > 1);
}

#[test]
fn a_project_without_osm_files_has_no_button() {
    let root = tempfile::tempdir().unwrap();
    let dir = project(root.path());
    let mut h = state_harness(app(root.path(), &dir));
    h.run_steps(4);
    assert_eq!(buttons(&h, "Import OSM data"), 0);
}

#[test]
fn a_refresh_asks_before_it_replaces_the_copy() {
    let root = tempfile::tempdir().unwrap();
    let dir = with_roads(root.path());
    let mut h = state_harness(app(root.path(), &dir));
    h.run_steps(4);
    h.get_by_label("Refresh…").click();
    h.run_steps(2);
    assert!(h.query_by_label_contains("replaces the copy").is_some());
    assert!(!h.state().osm_import_running());
    h.get_by_label("Cancel").click();
    h.run_steps(2);
    assert!(h.query_by_label_contains("replaces the copy").is_none());
    assert!(h.state().osm.status.is_none());
    h.get_by_label("Refresh…").click();
    h.run_steps(2);
    h.get_by_label("Refresh and replace the copy").click();
    h.run_steps(2);
    step_until(&mut h, |h| h.state().osm.status.is_some());
    let (failed, text) = h.state().osm.status.clone().unwrap();
    assert!(!failed, "{text}");
    assert!(text.starts_with("Refreshed"), "{text}");
    let manifest = std::fs::read_to_string(dir.join("osm/copy.toml")).unwrap();
    assert!(manifest.contains("refresh = true"), "{manifest}");
}

#[test]
fn a_failed_import_says_why_in_the_status_line() {
    let root = tempfile::tempdir().unwrap();
    let dir = without_copy(root.path());
    std::fs::remove_file(dir.join("osm/roads.osm.pbf")).unwrap();
    let mut h = state_harness(app(root.path(), &dir));
    h.run_steps(4);
    h.get_by_label("Import OSM data").click();
    step_until(&mut h, |h| h.state().osm.status.is_some());
    let (failed, text) = h.state().osm.status.clone().unwrap();
    assert!(failed && text.contains("does not exist"), "{text}");
    h.run_steps(2);
    assert!(h.query_all_by_label_contains("does not exist").count() >= 1);
}

#[test]
fn a_build_that_misses_the_copy_offers_the_import() {
    let root = tempfile::tempdir().unwrap();
    let dir = without_copy(root.path());
    let mut h = state_harness(app(root.path(), &dir));
    h.run_steps(4);
    // the settings hold the button; the build panel only after a build failed for want of the copy
    assert_eq!(buttons(&h, "Import OSM data"), 1);
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Build")
        .click();
    step_until(&mut h, |h| h.state().osm.build_needs);
    h.run_steps(2);
    assert!(log_text(h.state()).contains("naves osm import"));
    assert_eq!(buttons(&h, "Import OSM data"), 2);
    // importing from there makes the next build find the copy
    h.get_all_by_label("Import OSM data")
        .last()
        .unwrap()
        .click();
    step_until(&mut h, |h| h.state().osm.status.is_some());
    assert!(!h.state().osm.build_needs);
    h.run_steps(2);
    assert_eq!(buttons(&h, "Import OSM data"), 1);
}

#[test]
fn a_build_does_not_start_while_an_import_runs() {
    let root = tempfile::tempdir().unwrap();
    let dir = without_copy(root.path());
    let mut app = app(root.path(), &dir);
    app.start_osm_import(false).unwrap();
    assert_eq!(
        app.start_build().unwrap_err(),
        "An import is running; wait for it to end"
    );
    assert!(!app.building());
    assert_eq!(
        app.start_osm_import(false).unwrap_err(),
        "An import is already running in the editor"
    );
}
