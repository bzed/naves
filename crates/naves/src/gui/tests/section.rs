// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The sections of the side panels, the file rows and the head of the left panel.

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

use super::*;
use crate::gui::section::{file_row, section};

fn plain(ui_fn: impl FnMut(&mut egui::Ui) + 'static) -> Harness<'static> {
    Harness::builder()
        .with_context_setup(|ctx| crate::gui::theme::apply_theme(ctx, ThemeChoice::Dark))
        .with_size((300.0, 300.0))
        .build_ui(ui_fn)
}

#[test]
fn a_section_title_folds_its_body() {
    let mut h = plain(|ui| {
        section(ui, "test", "Place", Some("2 files"), true, |ui| {
            ui.label("Body text");
        });
    });
    h.run_steps(2);
    assert!(h.query_by_label("Body text").is_some(), "open by default");
    h.get_by_label("Place").click();
    h.run_steps(2);
    assert!(h.query_by_label("Body text").is_none(), "folded");
    h.get_by_label("Place").click();
    h.run_steps(2);
    assert!(h.query_by_label("Body text").is_some(), "open again");
}

#[test]
fn a_section_can_start_folded() {
    let mut h = plain(|ui| {
        section(ui, "test", "Earthwork shapes", Some("9"), false, |ui| {
            ui.label("Body text");
        });
    });
    h.run_steps(2);
    assert!(h.query_by_label("Body text").is_none());
    h.get_by_label("Earthwork shapes").click();
    h.run_steps(2);
    assert!(h.query_by_label("Body text").is_some());
}

#[test]
fn a_file_row_shows_the_name_and_the_path_on_hover() {
    let mut h = plain(|ui| file_row(ui, Path::new("osm/copy.osm.pbf")));
    h.run_steps(2);
    assert!(h.query_by_label("copy.osm.pbf").is_some());
    assert!(h.query_by_label("osm/copy.osm.pbf").is_none());
    h.get_by_label("copy.osm.pbf").hover();
    // egui holds a tooltip back for a moment after the pointer moved
    h.run_steps(10);
    assert!(
        h.query_by_label("osm/copy.osm.pbf").is_some()
            || h.query_by_value("osm/copy.osm.pbf").is_some(),
        "the full path is the tooltip"
    );
}

#[test]
fn the_level_head_names_the_active_level() {
    let root = tempfile::tempdir().unwrap();
    let dir = project(root.path());
    let mut h = state_harness(app(root.path(), &dir));
    step_until_settled(&mut h);
    assert!(h.query_by_label("Level 0 Project").is_some());
    h.get_by_label("4 Roads and paths").click();
    h.run_steps(3);
    assert!(h.query_by_label("Level 4 Roads and paths").is_some());
    assert!(h.query_by_label("Level 0 Project").is_none());
}

/// The titles of the sections in view, by the role their title row has.
fn section_titles(h: &Harness<'_, NavesApp>, titles: &[&str]) -> Vec<bool> {
    titles
        .iter()
        .map(|t| {
            h.query_by_role_and_label(egui::accesskit::Role::Button, t)
                .is_some()
        })
        .collect()
}

#[test]
fn the_project_panel_has_four_sections() {
    let root = tempfile::tempdir().unwrap();
    let dir = project(root.path());
    let mut h = state_harness(app(root.path(), &dir));
    step_until_settled(&mut h);
    let titles = ["Place", "Map size", "Satellite imagery", "Sources"];
    assert_eq!(section_titles(&h, &titles), [true; 4], "{titles:?}");
    let ys: Vec<f32> = titles
        .iter()
        .map(|t| h.get_by_label(t).rect().min.y)
        .collect();
    assert!(ys.windows(2).all(|w| w[0] < w[1]), "in this order: {ys:?}");
}

#[test]
fn level_0_shows_no_items() {
    let root = tempfile::tempdir().unwrap();
    let dir = project(root.path());
    let mut h = state_harness(app(root.path(), &dir));
    step_until_settled(&mut h);
    // nothing can be placed on the project: no search, no scope switch, no earthwork shapes
    assert!(h.query_by_label("Everything").is_none());
    assert!(h.query_by_label("Pad").is_none());
    assert!(h.query_by_label("Earthwork shapes").is_none());
}

#[test]
fn a_short_window_scrolls_the_left_panel() {
    let root = tempfile::tempdir().unwrap();
    let dir = project(root.path());
    let mut h = Harness::builder()
        .with_context_setup(|ctx| crate::gui::theme::apply_theme(ctx, ThemeChoice::Dark))
        .with_size((1280.0, 900.0))
        .build_ui_state(
            |ui, app: &mut NavesApp| {
                app.tick();
                app.show(ui);
            },
            app(root.path(), &dir),
        );
    h.run_steps(3);
    assert_eq!(h.query_all_by_label("Sources").count(), 1);
    h.get_by_label("Sources").scroll_to_me();
    h.run_steps(3);
    let title = h.get_by_label("Sources").rect();
    let dock_top = h
        .get_by_role_and_label(egui::accesskit::Role::Button, "Build")
        .rect()
        .min
        .y;
    assert!(
        title.max.y <= dock_top,
        "the last title is in view above the dock: {title:?}, dock at {dock_top}"
    );
    assert_eq!(h.query_all_by_label("Sources").count(), 1);
}
