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
    h.run_steps(3);
    assert!(h.query_by_label("Level 0 Project").is_some());
    h.get_by_label("4 Roads and paths").click();
    h.run_steps(3);
    assert!(h.query_by_label("Level 4 Roads and paths").is_some());
    assert!(h.query_by_label("Level 0 Project").is_none());
}
