// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The buildings the build did not place: the section of the Objects panel lists them by why they are not there, a
//! click takes the view to one, and the button of a row asks the build for it back or takes the wish away again.

use std::sync::Arc;

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::kittest::Queryable;
use naves_core::buildings::{BuildingId, DropReason};
use naves_export::building_stage::{BuildingStage, NotPlaced};

use super::built::{Setup, setup_with_the_models};
use super::*;
use crate::gui::edit::not_placed::{
    TITLE, WAITING, laid_out, meant_to_be, not_placed_of, stage_of,
};
use crate::gui::levels::Level;
use crate::gui::worker::RoadsState;

/// How many rows of the list the last frame laid out.
fn rows_laid_out(s: &Setup) -> usize {
    s.h.ctx
        .data(|d| d.get_temp::<usize>(laid_out()))
        .unwrap_or_default()
}

/// The last build of the roads of `s` with the buildings `not_placed` that it did not place: a map of these tests has
/// no building at all, so a test gives the generation the ones it needs.
fn with_buildings(s: &mut Setup, not_placed: Vec<NotPlaced>) {
    with_stage(s, stage_of(not_placed));
}

/// The last build of the roads of `s`, with `stage` as what it came to for the buildings.
fn with_stage(s: &mut Setup, stage: BuildingStage) {
    let app = s.h.state_mut();
    let mut changed = (*app.generated_roads().expect("the roads are built")).clone();
    changed.buildings = Some(stage);
    app.roads = RoadsState::Ready(Arc::new(changed));
    s.h.run_steps(3);
}

/// The section of the Objects level, open and in view: it is closed at the start, so a test opens it as a person does,
/// with the item list folded as a person folds it to reach the sections below.
fn open_the_section(s: &mut Setup) {
    s.level(Key::Num7);
    open_section(&mut s.h, TITLE);
}

/// The same for a window that shows the app without the setup around it.
fn open_section<State>(h: &mut Harness<'_, State>, title: &str) {
    // the item list is the tallest section of the panel: folded, the sections under it are in view
    let items = egui::Id::unique(("panel-section", "items"));
    h.ctx.data_mut(|d| d.insert_temp(items, false));
    h.run_steps(3);
    h.get_by_label(title).click();
    h.run_steps(3);
}

#[test]
fn no_section_without_buildings() {
    // the roads of these tests are built without buildings: the level shows the models placed and nothing else
    let mut s = setup_with_the_models();
    s.level(Key::Num7);
    assert!(
        s.h.query_by_label(TITLE).is_none(),
        "a build that placed no building has no list of them"
    );
    // with the buildings of a build: the section is there, closed at the start
    with_buildings(
        &mut s,
        vec![
            not_placed_of(7, DropReason::NoRoom, Some("Farm house")),
            not_placed_of(8, DropReason::NotYet, None),
        ],
    );
    s.level(Key::Num7);
    assert!(
        s.h.query_by_label(TITLE).is_some(),
        "the section of the buildings that do not stand"
    );
    assert!(
        s.h.query_by_label("No room, 1").is_none(),
        "closed at the start: no group of it is shown"
    );
    assert!(s.h.query_by_label("Bring back way 7").is_none());
}

#[test]
fn the_list_says_why() {
    let mut s = setup_with_the_models();
    with_buildings(
        &mut s,
        vec![
            not_placed_of(7, DropReason::NoRoom, Some("Farm house")),
            not_placed_of(8, DropReason::NoHeight, None),
            not_placed_of(9, DropReason::NoModel, None),
            not_placed_of(10, DropReason::Density, None),
            not_placed_of(11, DropReason::NotYet, None),
        ],
    );
    open_the_section(&mut s);
    // each group with its words and how many it holds, in the order of the list
    for words in [
        "No room, 1",
        "Ground too steep, 1",
        "No model of this kind, 1",
        "Left out by the density, 1",
        "In villages and towns, not built yet, 1",
    ] {
        assert!(
            s.h.query_by_label(words).is_some(),
            "{words}: the row of the group with its count"
        );
    }
    // a named building says its name and, under it, what it is and where OpenStreetMap has it
    assert!(
        s.h.query_by_role_and_label(Role::Button, "Farm house, way 7")
            .is_some(),
        "the row of the farm house, by its accessible name"
    );
    assert!(
        s.h.query_by_label("house, way 7").is_some(),
        "what it is and its element, under the name"
    );
    assert!(
        s.h.query_by_label("Bring back way 7").is_some(),
        "the button that asks for it back"
    );
    // the buildings of villages and towns are folded at the start: their rows are not laid out at all
    assert!(
        s.h.query_by_label("Bring back way 11").is_none(),
        "the villages and towns are closed at the start"
    );
    s.h.get_by_role_and_label(Role::Button, "In villages and towns, not built yet, 1")
        .click();
    s.h.run_steps(3);
    assert!(
        s.h.query_by_label("Bring back way 11").is_some(),
        "a click on the group opens it"
    );
    // a building that no model fits has a button that does nothing: a wish does not help it
    s.h.get_by_role_and_label(Role::Button, "Bring back way 9")
        .click();
    s.h.run_steps(3);
    assert!(
        s.saved().wanted.is_empty(),
        "no model of its kind fits, so asking for it in vain is not offered"
    );
}

#[test]
fn a_dropped_building_can_be_brought_back_and_undone() {
    let mut s = setup_with_the_models();
    with_buildings(
        &mut s,
        vec![
            not_placed_of(7, DropReason::NoRoom, Some("Farm house")),
            not_placed_of(8, DropReason::NoRoom, None),
        ],
    );
    open_the_section(&mut s);
    assert!(s.saved().wanted.is_empty(), "no wish yet");
    // a click on the text of the row puts the view on the place of the building, without leaving the level
    s.h.get_by_role_and_label(Role::Button, "Farm house, way 7")
        .click();
    s.h.run_steps(3);
    assert_eq!(s.h.state().panel.active, Level::Objects, "the level stays");
    let focus = s.focus().expect("the view is on the building");
    assert!(
        (focus.center.x - 100.0).hypot(focus.center.y - 100.0) < 0.5,
        "the view is on the place of the building: {:?}",
        focus.center
    );
    // the button asks for it back: one wish in the file, saved at once
    s.h.get_by_role_and_label(Role::Button, "Bring back way 7")
        .click();
    s.h.run_steps(3);
    let wanted = s.saved().wanted;
    assert_eq!(wanted.len(), 1, "{wanted:?}");
    assert_eq!(
        wanted[0].object,
        "building/way/7/0".parse().expect("a building object")
    );
    // and the row says so, with a button that takes the wish out of the file again
    assert!(
        s.h.query_by_label_contains("Wanted, house, way 7")
            .is_some(),
        "the row says that it is wanted"
    );
    assert!(
        s.h.query_by_label(WAITING).is_some(),
        "a wish that this generation does not have is placed when the roads are generated again"
    );
    s.h.get_by_role_and_label(Role::Button, "Undo way 7")
        .click();
    s.h.run_steps(3);
    assert!(
        s.saved().wanted.is_empty(),
        "the wish is out of the file again"
    );
    assert!(
        s.h.query_by_label(WAITING).is_none(),
        "no wish is waiting any more"
    );
    // one step each: Ctrl+Z brings the wish back and takes it away again
    s.key_with(Modifiers::CTRL, Key::Z);
    assert_eq!(s.saved().wanted.len(), 1, "the wish is back");
    s.key_with(Modifiers::CTRL, Key::Z);
    assert!(s.saved().wanted.is_empty(), "and gone again");
}

#[test]
fn a_wish_that_was_tried_and_placed_nowhere_says_so() {
    let mut s = setup_with_the_models();
    with_buildings(
        &mut s,
        vec![not_placed_of(7, DropReason::NoRoom, Some("Farm house"))],
    );
    open_the_section(&mut s);
    s.h.get_by_role_and_label(Role::Button, "Bring back way 7")
        .click();
    s.h.run_steps(3);
    assert_eq!(s.saved().wanted.len(), 1, "the wish is in the file");
    // the build is given the wish, and places the building nowhere all the same
    let mut one = not_placed_of(7, DropReason::NoRoom, Some("Farm house"));
    one.wanted = true;
    with_buildings(&mut s, vec![one]);
    // the section stays open while the generation changes
    s.h.run_steps(3);
    assert!(
        s.h.query_by_label("Wanted, still no room, house, way 7")
            .is_some(),
        "the row says what its reason says"
    );
    assert!(
        s.h.query_by_label(WAITING).is_none(),
        "the wish is in the generation that is shown: nothing waits"
    );
    assert!(
        s.h.query_by_label("Undo way 7").is_some(),
        "the wish can be taken back"
    );
}

#[test]
fn a_wish_the_generation_read_waits_for_nothing() {
    let mut s = setup_with_the_models();
    with_buildings(
        &mut s,
        vec![not_placed_of(7, DropReason::NoRoom, Some("Farm house"))],
    );
    open_the_section(&mut s);
    s.h.get_by_role_and_label(Role::Button, "Bring back way 7")
        .click();
    s.h.run_steps(3);
    // the build reads the wish and OpenStreetMap has the building no more, so it is in no list of the generation: the
    // wish is in the generation all the same, and nothing waits for it any more
    let mut stage = stage_of(Vec::new());
    stage.wanted = vec![BuildingId::Way(7)];
    with_stage(&mut s, stage);
    s.h.run_steps(3);
    assert_eq!(s.saved().wanted.len(), 1, "the wish is still in the file");
    assert!(
        s.h.query_by_label(WAITING).is_none(),
        "the generation read the wish: nothing waits for the roads to be generated again"
    );
}

#[test]
fn a_list_of_thousands_lays_out_only_the_rows_in_view() {
    let mut s = setup_with_the_models();
    // a map of a town: 5000 buildings of villages and towns, none of which is built yet
    with_buildings(
        &mut s,
        (0..5000)
            .map(|way| not_placed_of(way, DropReason::NotYet, None))
            .collect(),
    );
    open_the_section(&mut s);
    assert!(
        s.h.query_by_label("In villages and towns, not built yet, 5000")
            .is_some(),
        "the group says how many it holds"
    );
    // the group is closed: one row is laid out, its own
    s.h.run_steps(1);
    let closed = rows_laid_out(&s);
    assert!(
        closed <= 2,
        "{closed} rows laid out while the group is closed"
    );
    s.h.get_by_role_and_label(Role::Button, "In villages and towns, not built yet, 5000")
        .click();
    s.h.run_steps(3);
    let open = rows_laid_out(&s);
    assert!(open > 0, "the rows of the group are laid out");
    assert!(
        open < 40,
        "{open} of the 5000 rows were laid out: the list draws only the rows in view"
    );
}

/// The picture of the section, for the report of the task: `task-15a-list.png` beside its brief.
#[test]
#[ignore = "writes a picture to look at"]
fn picture_of_the_buildings_that_do_not_stand() {
    let mut s = setup_with_the_models();
    with_buildings(
        &mut s,
        vec![
            not_placed_of(7, DropReason::NoRoom, Some("Gasthof Post")),
            meant_to_be(not_placed_of(9, DropReason::NoHeight, None), "barn"),
            not_placed_of(10, DropReason::Density, Some("Wirtshaus am Markt")),
            meant_to_be(
                not_placed_of(11, DropReason::NoModel, None),
                "farm building",
            ),
            meant_to_be(not_placed_of(12, DropReason::NotYet, None), "house"),
        ],
    );
    open_the_section(&mut s);
    // one of them was asked for after this generation: its row says Wanted and its button takes the wish back, and the
    // line at the top of the section says when the wish is read
    s.h.get_by_role_and_label(Role::Button, "Bring back way 9")
        .click();
    s.h.run_steps(3);
    assert_eq!(s.saved().wanted.len(), 1, "the wish is in the file");
    picture(s.h.state_mut(), "task-15a-list.png", |h| {
        open_section(h, TITLE);
    });
}
