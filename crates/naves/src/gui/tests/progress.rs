// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the stack and the head of the left panel say while a level is generated, and when it failed.

use std::sync::mpsc::channel;

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

use super::*;
use crate::gui::worker::{RoadJob, RoadsMsg};

/// An app whose roads job is fed by the test: the project has no OpenStreetMap, so nothing else starts one.
fn fed(
    root: &Path,
) -> (
    Harness<'static, NavesApp>,
    std::sync::mpsc::Sender<RoadsMsg>,
) {
    let dir = project(root);
    let mut app = app(root, &dir);
    let (tx, rx) = channel();
    app.roads = RoadsState::Generating;
    app.roads_job = Some(RoadJob::from_channel(rx));
    (state_harness(app), tx)
}

fn value_of(h: &Harness<'_, NavesApp>, label: &str) -> String {
    h.get_by_label(label).value().unwrap_or_default()
}

#[test]
fn a_level_being_generated_says_its_stage_in_the_stack() {
    let root = tempfile::tempdir().unwrap();
    let (mut h, tx) = fed(root.path());
    tx.send(RoadsMsg::Progress("Placing the roads".into()))
        .unwrap();
    h.run_steps(3);
    assert_eq!(
        value_of(&h, "4 Roads and paths"),
        "Generating: placing the roads, 3 of 5 stages"
    );
    // the objects come out of the same generation
    assert_eq!(
        value_of(&h, "7 Objects"),
        "Generating: placing the roads, 3 of 5 stages"
    );
    assert_eq!(value_of(&h, "0 Project"), "");
}

#[test]
fn the_level_head_says_what_is_happening() {
    let root = tempfile::tempdir().unwrap();
    let (mut h, tx) = fed(root.path());
    tx.send(RoadsMsg::Progress(
        "Smoothing the road lines (2.0 s)".into(),
    ))
    .unwrap();
    h.get_by_label("4 Roads and paths").click();
    h.run_steps(3);
    assert!(
        h.query_by_label("Placing the roads, 3 of 5 stages")
            .is_some(),
        "a step inside a stage names the stage"
    );
    tx.send(RoadsMsg::Progress("Checking the roads".into()))
        .unwrap();
    h.run_steps(3);
    assert!(
        h.query_by_label("Checking the roads, 5 of 5 stages")
            .is_some()
    );
}

#[test]
fn a_failed_level_says_why_in_the_stack() {
    let root = tempfile::tempdir().unwrap();
    let (mut h, tx) = fed(root.path());
    tx.send(RoadsMsg::Failed("the pieces cannot be read".into()))
        .unwrap();
    h.run_steps(3);
    assert_eq!(
        value_of(&h, "4 Roads and paths"),
        "▲ Failed: the pieces cannot be read"
    );
    h.get_by_label("4 Roads and paths").hover();
    // egui holds a tooltip back for a moment after the pointer moved
    h.run_steps(10);
    assert!(
        h.query_by_label_contains("could not be generated: the pieces cannot be read")
            .is_some(),
        "the reason is the tooltip"
    );
    h.get_by_label("4 Roads and paths").click();
    h.run_steps(3);
    assert!(
        h.query_by_label("▲ Not generated: the pieces cannot be read")
            .is_some(),
        "the level head says it too"
    );
}

#[test]
fn missing_tools_are_a_failed_level() {
    let root = tempfile::tempdir().unwrap();
    let (mut h, tx) = fed(root.path());
    tx.send(RoadsMsg::ToolsMissing(
        "Steam not found; set STEAM_ROOT".into(),
    ))
    .unwrap();
    h.run_steps(3);
    assert_eq!(
        value_of(&h, "7 Objects"),
        "▲ Failed: Steam not found; set STEAM_ROOT"
    );
}

#[test]
fn a_level_that_is_done_says_nothing() {
    let root = tempfile::tempdir().unwrap();
    let dir = with_roads(root.path());
    let mut app = app(root.path(), &dir);
    wait_for_the_roads(&mut app);
    assert!(matches!(app.roads, RoadsState::Ready(_)));
    let mut h = state_harness(app);
    step_until_settled(&mut h);
    assert_eq!(value_of(&h, "4 Roads and paths"), "");
    assert_eq!(value_of(&h, "7 Objects"), "");
}

#[test]
fn a_level_that_failed_is_listed_under_problems() {
    let root = tempfile::tempdir().unwrap();
    let (mut h, tx) = fed(root.path());
    tx.send(RoadsMsg::ToolsMissing(
        "Steam not found; set STEAM_ROOT".into(),
    ))
    .unwrap();
    h.run_steps(3);
    let rows = &h.state().problems.rows;
    let row = rows
        .iter()
        .find(|p| p.message.contains("Steam not found; set STEAM_ROOT"))
        .unwrap_or_else(|| panic!("not a problem: {rows:?}"));
    assert_eq!(
        row.message,
        "The roads and objects could not be generated: Steam not found; set STEAM_ROOT"
    );
    // the list follows the active level: a problem of no level is seen from every one, level 0 too
    assert_eq!(row.level, None);
}

#[test]
fn a_map_that_cannot_be_read_is_listed_under_problems() {
    let root = tempfile::tempdir().unwrap();
    let dir = project(root.path());
    let mut app = app(root.path(), &dir);
    app.job = None;
    app.heightmap = HeightmapState::Failed("the DEM is damaged".into());
    let mut h = state_harness(app);
    step_until_settled(&mut h);
    assert!(
        h.state()
            .problems
            .rows
            .iter()
            .any(|p| p.message == "The terrain could not be read: the DEM is damaged"),
        "{:?}",
        h.state().problems.rows
    );
}
