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

/// Clicks the first widget labelled `label` through AccessKit, as a screen reader would: on the Project level the
/// settings sit below the item list, out of the test window.
fn press(h: &mut Harness<'_, NavesApp>, label: &str) {
    h.get_all_by_label(label).next().unwrap().click_accesskit();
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
    press(&mut h, "Import OSM data");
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

/// The data of the map view once it is ready.
fn ready(h: &Harness<'_, NavesApp>) -> Option<std::sync::Arc<crate::gui::worker::MapData>> {
    match &h.state().heightmap {
        HeightmapState::Ready(data) => Some(std::sync::Arc::clone(data)),
        _ => None,
    }
}

#[test]
fn a_missing_copy_leaves_the_map_and_offers_the_import() {
    let root = tempfile::tempdir().unwrap();
    let dir = without_copy(root.path());
    let mut h = state_harness(app(root.path(), &dir));
    step_until(&mut h, |h| ready(h).is_some());
    let data = ready(&h).unwrap();
    let problem = data.copy_problem.clone().expect("the copy is missing");
    assert!(problem.contains("naves osm import"), "{problem}");
    h.run_steps(2);
    // the banner says what the map lacks, and its button sits next to it (the settings hold the other one)
    assert!(
        h.query_by_label_contains("drawn without the ground that OpenStreetMap gives")
            .is_some()
    );
    assert_eq!(buttons(&h, "Import OSM data"), 2);
    // importing from the banner makes the copy and takes the banner away; the elevation is not read again
    press(&mut h, "Import OSM data");
    step_until(&mut h, |h| h.state().osm.status.is_some());
    step_until(&mut h, |h| {
        ready(h).is_some_and(|d| d.copy_problem.is_none())
    });
    let after = ready(&h).unwrap();
    assert!(
        std::sync::Arc::ptr_eq(&data.heightmap, &after.heightmap),
        "the heightmap is kept"
    );
    h.run_steps(2);
    assert!(
        h.query_by_label_contains("drawn without the ground that OpenStreetMap gives")
            .is_none()
    );
}

#[test]
fn a_copy_that_does_not_cover_the_map_is_a_banner_too() {
    let root = tempfile::tempdir().unwrap();
    let dir = with_roads(root.path());
    // the copy's window shrinks: the map's north part is no longer inside it
    let (_, mut manifest) = naves_core::osmcopy::load_copy(&dir).unwrap().unwrap();
    manifest.import[0].window.north -= 0.01;
    std::fs::write(
        dir.join("osm/copy.toml"),
        naves_core::osmcopy::render_manifest(&manifest).unwrap(),
    )
    .unwrap();
    let mut h = state_harness(app(root.path(), &dir));
    step_until(&mut h, |h| ready(h).is_some());
    let problem = ready(&h).unwrap().copy_problem.clone().unwrap();
    assert!(
        problem.contains("left the imported OpenStreetMap area"),
        "{problem}"
    );
}

#[test]
fn an_import_reports_its_progress_in_the_log() {
    let root = tempfile::tempdir().unwrap();
    let dir = without_copy(root.path());
    let mut h = state_harness(app(root.path(), &dir));
    h.run_steps(4);
    press(&mut h, "Import OSM data");
    step_until(&mut h, |h| h.state().osm.status.is_some());
    let log = log_text(h.state());
    assert!(log.contains("Reading the OSM extracts, pass 1:"), "{log}");
    assert!(log.contains("Imported "), "{log}");
}

#[test]
fn an_import_that_changes_nothing_does_not_reload_the_map() {
    let root = tempfile::tempdir().unwrap();
    let dir = with_roads(root.path());
    let mut h = state_harness(app(root.path(), &dir));
    step_until(&mut h, |h| ready(h).is_some());
    let before = ready(&h).unwrap();
    assert!(before.copy_problem.is_none());
    press(&mut h, "Import OSM data");
    step_until(&mut h, |h| h.state().osm.status.is_some());
    h.run_steps(3);
    let (_, text) = h.state().osm.status.clone().unwrap();
    assert!(text.contains("nothing to do"), "{text}");
    assert!(h.state().job.is_none());
    assert!(
        std::sync::Arc::ptr_eq(&before, &ready(&h).unwrap()),
        "the map data is the same"
    );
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
fn a_project_without_extracts_offers_to_fetch_them() {
    let root = tempfile::tempdir().unwrap();
    // no extract listed: there is nothing to import, so the settings offer the download instead
    let dir = project(&root.path().join("a"));
    let mut h = state_harness(app(&root.path().join("a"), &dir));
    h.run_steps(4);
    assert_eq!(buttons(&h, "Fetch OSM data"), 1);
    assert_eq!(buttons(&h, "Import OSM data"), 0);
    // with an extract listed the fetch has nothing to do, and the import button takes its place
    let dir = without_copy(&root.path().join("b"));
    let mut h = state_harness(app(&root.path().join("b"), &dir));
    h.run_steps(4);
    assert_eq!(buttons(&h, "Fetch OSM data"), 0);
    assert!(buttons(&h, "Import OSM data") >= 1);
}

#[test]
fn a_refresh_asks_before_it_replaces_the_copy() {
    let root = tempfile::tempdir().unwrap();
    let dir = with_roads(root.path());
    let mut h = state_harness(app(root.path(), &dir));
    h.run_steps(4);
    press(&mut h, "Refresh…");
    h.run_steps(2);
    assert!(h.query_by_label_contains("replaces the copy").is_some());
    assert!(!h.state().osm_import_running());
    press(&mut h, "Cancel");
    h.run_steps(2);
    assert!(h.query_by_label_contains("replaces the copy").is_none());
    assert!(h.state().osm.status.is_none());
    press(&mut h, "Refresh…");
    h.run_steps(2);
    press(&mut h, "Refresh and replace the copy");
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
    press(&mut h, "Import OSM data");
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
    step_until(&mut h, |h| ready(h).is_some());
    h.run_steps(2);
    // the settings and the banner over the map hold the button; the build panel only after a build failed for
    // want of the copy
    assert_eq!(buttons(&h, "Import OSM data"), 2);
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Build")
        .click();
    step_until(&mut h, |h| h.state().osm.build_needs);
    h.run_steps(2);
    assert!(log_text(h.state()).contains("naves osm import"));
    assert_eq!(buttons(&h, "Import OSM data"), 3);
    // importing from there makes the next build find the copy
    h.get_all_by_label("Import OSM data")
        .last()
        .unwrap()
        .click();
    step_until(&mut h, |h| h.state().osm.status.is_some());
    assert!(!h.state().osm.build_needs);
    step_until(&mut h, |h| {
        ready(h).is_some_and(|d| d.copy_problem.is_none())
    });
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

#[test]
fn new_surfaces_after_an_import_keep_the_imagery_warnings() {
    let root = tempfile::tempdir().unwrap();
    let dir = without_copy(root.path());
    let mut h = state_harness(app(root.path(), &dir));
    step_until(&mut h, |h| ready(h).is_some());
    // what the imagery merge said when the map was loaded
    h.state_mut()
        .merge_problems
        .push(crate::gui::problems::Problem::note(
            "an imagery note".to_string(),
        ));
    press(&mut h, "Import OSM data");
    step_until(&mut h, |h| {
        ready(h).is_some_and(|d| d.copy_problem.is_none())
    });
    h.run_steps(2);
    let notes: Vec<_> = h
        .state()
        .merge_problems
        .iter()
        .map(|p| p.message.clone())
        .collect();
    assert_eq!(notes, ["an imagery note"], "the imagery did not change");
}

#[test]
fn the_refresh_question_is_asked_once_where_refresh_was_clicked() {
    let root = tempfile::tempdir().unwrap();
    let dir = without_copy(root.path());
    let mut h = state_harness(app(root.path(), &dir));
    step_until(&mut h, |h| ready(h).is_some());
    h.run_steps(2);
    // the banner and the settings both have the buttons
    assert_eq!(buttons(&h, "Refresh…"), 2);
    press(&mut h, "Refresh…");
    h.run_steps(2);
    assert_eq!(
        h.query_all_by_label_contains("replaces the copy").count(),
        1
    );
    assert_eq!(buttons(&h, "Refresh and replace the copy"), 1);
}

#[test]
fn the_ground_panel_says_its_shares_lack_the_openstreetmap_ground() {
    let root = tempfile::tempdir().unwrap();
    let note = "Without OpenStreetMap";
    for (dir, missing) in [
        (without_copy(&root.path().join("a")), true),
        (with_roads(&root.path().join("b")), false),
    ] {
        let mut h = state_harness(app(root.path(), &dir));
        h.state_mut().panel.active = crate::gui::levels::Level::Ground;
        step_until(&mut h, |h| ready(h).is_some());
        h.run_steps(2);
        assert!(
            h.query_by_label_contains("Grass").is_some(),
            "the shares are shown"
        );
        assert_eq!(
            h.query_by_label_contains(note).is_some(),
            missing,
            "{}",
            dir.display()
        );
    }
}

#[test]
fn an_import_starts_the_roads_again_from_the_new_copy() {
    let root = tempfile::tempdir().unwrap();
    let dir = without_copy(root.path());
    let mut h = state_harness(app(root.path(), &dir));
    // without a copy the roads started on open and failed: the extract is listed, the copy is not there
    step_until(&mut h, |h| {
        !matches!(h.state().roads, RoadsState::Generating)
    });
    match &h.state().roads {
        RoadsState::Failed(error) => assert!(error.contains("naves osm import"), "{error}"),
        _ => panic!("the roads did not fail without the copy"),
    }
    h.state_mut().start_osm_import(false).unwrap();
    step_until(&mut h, |h| !h.state().osm_import_running());
    // the import's end starts them again, no key pressed, and they are read from the new copy
    assert!(matches!(h.state().roads, RoadsState::Generating));
    step_until(&mut h, |h| {
        !matches!(h.state().roads, RoadsState::Generating)
    });
    match &h.state().roads {
        RoadsState::Ready(generated) => assert_ne!(generated.features.len(), 0),
        RoadsState::Failed(e) | RoadsState::ToolsMissing(e) => panic!("{e}"),
        _ => panic!("the roads are not there"),
    }
}
