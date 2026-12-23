// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The Import OSM data button of the settings and of the build panel.

use egui_kittest::kittest::Queryable;
use naves_core::weather::{RealWeather, WeatherSettings};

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

// ---- "Get missing data": every input the project lacks, fetched in the background ----

/// The project with a height model, a land cover file, a tree cover file, an OpenStreetMap extract and a real
/// weather table, all of them there already: only the imagery is missing.
fn all_but_imagery(root: &Path) -> PathBuf {
    let dir = project(root);
    std::fs::create_dir_all(dir.join("landcover")).unwrap();
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/landcover/koenigssee.tif"),
        dir.join("landcover/ground.tif"),
    )
    .unwrap();
    std::fs::create_dir_all(dir.join("osm")).unwrap();
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/osm/koenigssee_roads.osm.pbf"),
        dir.join("osm/roads.osm.pbf"),
    )
    .unwrap();
    // the tree cover has to cover the map to count, so it is a real file
    let cover = naves_export::geotiff_write::CoverMosaic {
        width: 4,
        height: 4,
        data: vec![50; 16],
    };
    let bounds = naves_core::landcover::GeoWindow {
        south: 47.0,
        west: 12.0,
        north: 48.0,
        east: 14.0,
    };
    naves_export::geotiff_write::write_cover(&dir.join("treecover/own.tif"), &cover, bounds)
        .unwrap();
    let mut p = Project::load(&dir).unwrap();
    p.sources.tree_cover = vec![naves_core::project::TreeCoverFile {
        path: "treecover/own.tif".into(),
        attribution: "credit".to_string(),
        licence: "CC BY 4.0".to_string(),
        non_commercial: false,
        low_growth: false,
    }];
    p.sources.land_cover = vec!["landcover/ground.tif".into()];
    p.sources.osm = vec!["osm/roads.osm.pbf".into()];
    // so that the run does not go to Open-Meteo for a table that is there
    p.weather = Some(WeatherSettings {
        real: Some(RealWeather {
            source: "Open-Meteo ERA5-Land / ERA5, 1991-2020".to_string(),
            fetched_year: 2026,
            lat: 47.55,
            lon: 12.975,
            ref_elevation_m: 480.0,
            t_max_c: [
                2.0, 3.0, 8.0, 13.0, 18.0, 21.0, 23.0, 23.0, 19.0, 13.0, 7.0, 3.0,
            ],
            t_min_c: [
                -4.0, -3.0, 0.0, 3.0, 7.0, 10.0, 12.0, 12.0, 9.0, 5.0, 1.0, -3.0,
            ],
            wet_days: [0.3; 12],
            snow_share: [0.1; 12],
            cloud_cover: [0.6; 12],
            rel_humidity: [0.75; 12],
            wind_dir_deg: [200.0; 12],
            wind_speed_ms: [3.0; 12],
        }),
        ..WeatherSettings::default()
    });
    p.save(&dir).unwrap();
    dir
}

/// A catalogue that makes the imagery source a WMS, so that the fetch goes through the network of the test.
fn wms_catalog(root: &Path) -> PathBuf {
    let path = root.join("imagery-sources.toml");
    std::fs::write(
        &path,
        "[[source]]\nid = \"sentinel2-scenes\"\nname = \"WMS test\"\nkind = \"wms\"\n\
         url = \"https://example.org/wms\"\nlayer = \"ortho\"\nmax_px = 2000\nnative_m = 10.0\n\
         licence = \"CC BY 4.0\"\nattribution = \"Test credit\"\n",
    )
    .unwrap();
    path
}

#[test]
fn get_missing_data_runs_in_the_background() {
    let root = tempfile::tempdir().unwrap();
    let dir = all_but_imagery(root.path());
    // the network holds the answer back until the test lets it through, so that the run cannot end before the
    // editor had a frame to draw
    let gate = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut app = app(root.path(), &dir)
        .with_offline_servers()
        .with_http(std::sync::Arc::new(FakeWms {
            gate: Some(std::sync::Arc::clone(&gate)),
        }));
    app.user_catalog = Some(wms_catalog(root.path()));
    let mut h = state_harness(app);
    step_until(&mut h, |h| ready(h).is_some());
    h.run_steps(2);
    // the one image the project lists is gone: the run fetches the imagery, and the file it writes takes the place
    // of that line. Written after the map was read, because a map is not drawn from a listed image that is gone.
    let mut p = Project::load(&dir).unwrap();
    p.sources.imagery = vec![naves_core::project::ImageryFile {
        path: "imagery/gone.tif".into(),
        attribution: "credit".to_string(),
        licence: "CC BY 4.0".to_string(),
        non_commercial: false,
    }];
    p.save(&dir).unwrap();
    // the button sits at the top of the Sources section
    assert_eq!(buttons(&h, "Get missing data"), 1);
    press(&mut h, "Get missing data");
    h.run_steps(2);
    // it works in the background: the editor keeps drawing while the fetch waits for its answer
    assert!(h.state().get_missing_running());
    assert!(
        h.query_by_label_contains("Fetching: see the log").is_some(),
        "the button does not say that it works"
    );
    gate.store(true, std::sync::atomic::Ordering::SeqCst);
    step_until(&mut h, |h| !h.state().get_missing_running());
    step_until(&mut h, |h| ready(h).is_some());
    h.run_steps(2);
    let (failed, text) = h.state().missing.status.clone().expect("a status line");
    assert!(!failed, "{text}");
    assert!(text.contains("every input now"), "{text}");
    // the log says what every kind did: the four that were there were left alone, the imagery was added
    let log = log_text(h.state());
    for kind in ["elevation", "land cover", "tree cover", "OpenStreetMap"] {
        assert!(
            log.contains(&format!("{kind}: left alone")),
            "{kind} in:\n{log}"
        );
    }
    assert!(log.contains("imagery: added "), "{log}");
    // the image that was listed but gone was replaced: the log names it, and it is off the list
    assert!(
        log.contains("imagery: replaced imagery/gone.tif (not on disk)"),
        "{log}"
    );
    // the project lists the image and keeps the other files where they were
    let listed = Project::load(&dir).unwrap();
    assert_eq!(
        listed.sources.imagery.len(),
        1,
        "{:?}",
        listed.sources.imagery
    );
    assert_ne!(
        listed.sources.imagery[0].path,
        PathBuf::from("imagery/gone.tif"),
        "the gone image is still on the list"
    );
    assert_eq!(
        listed.sources.land_cover,
        vec![PathBuf::from("landcover/ground.tif")]
    );
    assert_eq!(
        listed.sources.dem,
        vec![PathBuf::from("dem/koenigssee.tif")]
    );
    // and a second run finds nothing to do
    h.state_mut().start_get_missing_data().unwrap();
    step_until(&mut h, |h| !h.state().get_missing_running());
    let (failed, text) = h.state().missing.status.clone().unwrap();
    assert!(!failed, "{text}");
    assert!(text.contains("nothing to fetch"), "{text}");
}

#[test]
fn get_missing_data_asks_the_servers_of_the_editor() {
    let root = tempfile::tempdir().unwrap();
    let dir = all_but_imagery(root.path());
    let mut p = Project::load(&dir).unwrap();
    p.sources.land_cover = Vec::new();
    p.save(&dir).unwrap();
    let mut app = app(root.path(), &dir)
        .with_offline_servers()
        .with_http(std::sync::Arc::new(FakeWms { gate: None }));
    app.user_catalog = Some(wms_catalog(root.path()));
    let mut h = state_harness(app);
    step_until(&mut h, |h| ready(h).is_some());
    h.state_mut().start_get_missing_data().unwrap();
    step_until(&mut h, |h| !h.state().get_missing_running());
    // nothing listens there: the run cannot have left this machine
    let (failed, text) = h.state().missing.status.clone().expect("a status line");
    assert!(failed, "{text}");
    assert!(
        h.state().log.iter().any(
            |line| matches!(line, crate::gui::Line::Error(text) if text.contains("http://127.0.0.1:1/"))
        ),
        "{text}"
    );
}

/// The project of [`all_but_imagery`] with an image on disk instead, and no real weather table: `Get missing data`
/// then has nothing but the weather to fetch.
fn all_but_weather(root: &Path) -> PathBuf {
    let dir = all_but_imagery(root);
    std::fs::create_dir_all(dir.join("imagery")).unwrap();
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/imagery/sentinel2_crop.tif"),
        dir.join("imagery/scene.tif"),
    )
    .unwrap();
    let mut p = Project::load(&dir).unwrap();
    p.weather = None;
    p.sources.imagery = vec![naves_core::project::ImageryFile {
        path: "imagery/scene.tif".into(),
        attribution: "credit".to_string(),
        licence: "CC BY 4.0".to_string(),
        non_commercial: false,
    }];
    p.save(&dir).unwrap();
    dir
}

/// The days of one month of `year`, as the calendar has them.
fn days_in_month(year: i32, month: u8) -> u8 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 => 29,
        _ => 28,
    }
}

/// An answer of the Open-Meteo archive for the whole reference period 1991 to 2020, one value per day from `value`
/// of the month. A month needs 300 valid days (`MIN_VALID_DAYS_PER_MONTH`), so the whole period is needed.
fn archive_answer(elevation: f64, columns: &[(&str, &dyn Fn(u8) -> f64)]) -> Vec<u8> {
    let mut time = Vec::new();
    let mut months = Vec::new();
    for year in 1991..=2020 {
        for month in 1..=12 {
            for day in 1..=days_in_month(year, month) {
                time.push(format!("{year:04}-{month:02}-{day:02}"));
                months.push(month);
            }
        }
    }
    let mut daily = serde_json::Map::new();
    daily.insert("time".to_string(), serde_json::json!(time));
    for (name, value) in columns {
        let values: Vec<f64> = months.iter().map(|month| value(*month)).collect();
        daily.insert((*name).to_string(), serde_json::json!(values));
    }
    serde_json::to_vec(&serde_json::json!({
        "latitude": 47.55,
        "longitude": 12.975,
        "elevation": elevation,
        "daily_units": {"time": "iso8601"},
        "daily": daily,
    }))
    .unwrap()
}

/// The answer to one archive query of the weather fetch, the temperatures of one model and the rest of the other.
fn archive_answer_for(url: &str) -> Result<Vec<u8>, FetchError> {
    if url.contains("models=era5_land") {
        Ok(archive_answer(
            523.0,
            &[
                ("temperature_2m_max", &|month: u8| 8.0 + f64::from(month)),
                ("temperature_2m_min", &|month: u8| f64::from(month) - 2.0),
            ],
        ))
    } else if url.contains("models=era5") {
        Ok(archive_answer(
            480.0,
            &[
                ("precipitation_sum", &|month: u8| {
                    if month.is_multiple_of(2) { 5.0 } else { 0.0 }
                }),
                ("snowfall_sum", &|_: u8| 0.0),
                ("cloud_cover_mean", &|_: u8| 50.0),
                ("relative_humidity_2m_mean", &|_: u8| 70.0),
                ("wind_speed_10m_max", &|_: u8| 5.0),
                ("wind_direction_10m_dominant", &|_: u8| 180.0),
            ],
        ))
    } else {
        Err(FetchError::Other(format!(
            "not an Open-Meteo archive request: {url}"
        )))
    }
}

/// An archive that answers the weather fetch, whatever host it is asked for: the run has no other input to fetch.
/// `gate` holds the answer back until the test lets it through.
struct FakeArchive {
    gate: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
}

impl Http for FakeArchive {
    fn get(&self, url: &str, _max: u64, out: &mut dyn std::io::Write) -> Result<(), FetchError> {
        if let Some(gate) = &self.gate {
            let deadline = Instant::now() + crate::gui::testing::HANG_GUARD;
            while !gate.load(std::sync::atomic::Ordering::SeqCst) && Instant::now() < deadline {
                std::thread::yield_now();
            }
        }
        let answer = archive_answer_for(url)?;
        out.write_all(&answer).map_err(|why| FetchError::Http {
            url: url.to_string(),
            why: why.to_string(),
        })
    }

    fn post_json(&self, url: &str, _body: &str, _max: u64) -> Result<Vec<u8>, FetchError> {
        Err(FetchError::Http {
            url: url.to_string(),
            why: "no search in this test".to_string(),
        })
    }
}

#[test]
fn a_fetched_weather_table_survives_a_settings_change() {
    let root = tempfile::tempdir().unwrap();
    let dir = all_but_weather(root.path());
    // the archive holds its answer back until the test lets it through, so that the run cannot end before the
    // editor had a frame to draw
    let gate = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut app = app(root.path(), &dir)
        .with_offline_servers()
        .with_http(std::sync::Arc::new(FakeArchive {
            gate: Some(std::sync::Arc::clone(&gate)),
        }));
    app.user_catalog = None;
    let mut h = state_harness(app);
    step_until(&mut h, |h| ready(h).is_some());
    h.run_steps(2);
    // the run writes [weather.real] and nothing else: every other input is on disk
    press(&mut h, "Get missing data");
    h.run_steps(2);
    assert!(h.state().get_missing_running());
    gate.store(true, std::sync::atomic::Ordering::SeqCst);
    step_until(&mut h, |h| !h.state().get_missing_running());
    let (failed, text) = h.state().missing.status.clone().expect("a status line");
    assert!(!failed, "{text}");
    assert!(text.contains("the real weather written"), "{text}");
    let written = Project::load(&dir).unwrap();
    assert!(
        written
            .weather
            .is_some_and(|weather| weather.real.is_some()),
        "the run wrote no weather table"
    );
    // the next change to the settings saves the project: it holds the table the run wrote, not the one it was
    // opened with
    assert!(h.state_mut().form.commit(), "the settings did not save");
    let saved = Project::load(&dir).unwrap();
    assert!(
        saved.weather.is_some_and(|weather| weather.real.is_some()),
        "the settings dropped the weather table"
    );
}

/// A local Overpass API that answers every request with `body`. It reads each whole request (head and body) before
/// it answers: closing a socket with unread data resets the connection on Windows.
fn overpass(body: Vec<u8>) -> String {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut request = Vec::new();
            let mut chunk = [0_u8; 4096];
            let mut want = usize::MAX;
            while request.len() < want {
                let Ok(n) = stream.read(&mut chunk) else {
                    break;
                };
                if n == 0 {
                    break;
                }
                request.extend_from_slice(&chunk[..n]);
                if let Some(end) = request.windows(4).position(|w| w == b"\r\n\r\n") {
                    let head = String::from_utf8_lossy(&request[..end]).to_ascii_lowercase();
                    let length = head
                        .lines()
                        .find_map(|l| l.strip_prefix("content-length:"))
                        .and_then(|v| v.trim().parse::<usize>().ok())
                        .unwrap_or(0);
                    want = end + 4 + length;
                }
            }
            let head = format!(
                "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                body.len()
            );
            // the client may have gone already: the test then fails on its own assertions
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(&body);
        }
    });
    format!("http://{addr}/api/interpreter")
}

#[test]
fn the_fetch_button_downloads_lists_and_imports_the_data() {
    let root = tempfile::tempdir().unwrap();
    let dir = project(root.path());
    let body = std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/corpus/osm_overpass_json/valid"),
    )
    .unwrap();
    let mut app = app(root.path(), &dir);
    app.osm.overpass = Some(overpass(body));
    let mut h = state_harness(app);
    h.run_steps(4);
    press(&mut h, "Fetch OSM data");
    h.run_steps(1);
    assert!(h.state().osm_import_running());
    // a second start while the first runs is refused
    assert!(h.state_mut().start_osm_fetch().is_err());
    step_until(&mut h, |h| {
        !h.state().osm_import_running() && h.state().osm.status.is_some()
    });
    let (failed, text) = h.state().osm.status.clone().unwrap();
    assert!(!failed, "{text}");
    assert!(text.starts_with("Fetched "), "{text}");
    assert!(dir.join("osm/overpass.osm.pbf").is_file());
    let listed = Project::load(&dir).unwrap().sources.osm;
    assert_eq!(listed, [PathBuf::from("osm/overpass.osm.pbf")]);
    // the settings now list the extract and offer the import instead of the fetch
    h.run_steps(4);
    assert_eq!(buttons(&h, "Fetch OSM data"), 0);
    assert!(buttons(&h, "Import OSM data") >= 1);
}

#[test]
fn a_failed_fetch_says_why_under_the_button() {
    let root = tempfile::tempdir().unwrap();
    let dir = project(root.path());
    let mut app = app(root.path(), &dir);
    app.osm.overpass = Some(overpass(b"not json".to_vec()));
    let mut h = state_harness(app);
    h.run_steps(4);
    press(&mut h, "Fetch OSM data");
    step_until(&mut h, |h| {
        !h.state().osm_import_running() && h.state().osm.status.is_some()
    });
    let (failed, _) = h.state().osm.status.clone().unwrap();
    assert!(failed);
    assert_eq!(buttons(&h, "Fetch OSM data"), 1);
}
