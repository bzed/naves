// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The tool rail and the items panel: the project has neither, the Ground level has both, and a fake level has both.

use egui::accesskit::Role;
use egui::{Event, Modifiers, PointerButton};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

use super::*;
use crate::gui::levels::Level;
use crate::gui::palette::{PaletteItem, filter};
use crate::gui::shortcuts::ToolId;
use crate::gui::testing::{FAKE_LEVEL, FakeViewport, take_tool_events};
use crate::gui::viewport::map::MapViewport;
use crate::gui::viewport::{Pointed, ViewEvent, Viewport, WorldPoint};

/// The fake level (6) is active.
fn started(root: &Path) -> Harness<'static, NavesApp> {
    let dir = project(root);
    let mut h = state_harness(app(root, &dir).with_extra_level(&FAKE_LEVEL));
    step_until_settled(&mut h);
    h.key_press(egui::Key::Num6);
    h.run_steps(3);
    h
}

fn tool(h: &Harness<'_, NavesApp>) -> ToolId {
    h.state().tool
}

#[test]
fn the_project_shows_no_rail_and_no_palette() {
    let root = tempfile::tempdir().unwrap();
    let dir = project(root.path());
    let mut h = state_harness(app(root.path(), &dir));
    h.key_press(egui::Key::Num0);
    h.run_steps(3);
    assert!(h.query_by_label_contains(" Select").is_none());
    assert!(h.query_by_label("Search items").is_none());
}

#[test]
fn the_rail_shows_the_level_s_tools() {
    let root = tempfile::tempdir().unwrap();
    let h = started(root.path());
    for label in ["Esc Select", "T Place", "Shift+C Compose"] {
        assert!(h.query_by_label(label).is_some(), "{label}");
    }
}

#[test]
fn only_letters_that_apply_are_drawn() {
    let root = tempfile::tempdir().unwrap();
    let h = started(root.path());
    for label in ["G Move", "R Rotate", "Shift+R Scale"] {
        assert!(h.query_by_label(label).is_none(), "{label}");
    }
}

#[test]
fn a_letter_picks_the_tool() {
    let root = tempfile::tempdir().unwrap();
    let mut h = started(root.path());
    assert_eq!(tool(&h), ToolId::SELECT);
    h.key_press(egui::Key::T);
    h.run_steps(3);
    assert_eq!(tool(&h), ToolId::ADD);
    h.key_press_modifiers(Modifiers::SHIFT, egui::Key::C);
    h.run_steps(3);
    assert_eq!(tool(&h), ToolId::COMPOSITION);
    h.key_press(egui::Key::W);
    h.run_steps(3);
    assert_eq!(tool(&h), ToolId::COMPOSITION, "this level has no Move");
}

#[test]
fn a_click_on_the_rail_picks_it_too() {
    let root = tempfile::tempdir().unwrap();
    let mut h = started(root.path());
    h.get_by_label("T Place").click();
    h.run_steps(3);
    assert_eq!(tool(&h), ToolId::ADD);
}

#[test]
fn esc_returns_to_select() {
    let root = tempfile::tempdir().unwrap();
    let mut h = started(root.path());
    h.key_press(egui::Key::T);
    h.run_steps(3);
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert_eq!(tool(&h), ToolId::SELECT);
}

#[test]
fn changing_the_level_returns_to_select() {
    let root = tempfile::tempdir().unwrap();
    let mut h = started(root.path());
    h.key_press(egui::Key::T);
    h.run_steps(3);
    h.key_press(egui::Key::Num1);
    h.run_steps(3);
    assert_eq!(tool(&h), ToolId::SELECT);
}

#[test]
fn the_status_line_follows_the_tool() {
    let root = tempfile::tempdir().unwrap();
    let mut h = started(root.path());
    assert!(h.query_by_label_contains("Fake level:").is_some());
    h.key_press(egui::Key::T);
    h.run_steps(3);
    assert!(h.query_by_label_contains("Place: click").is_some());
    assert!(h.query_by_label_contains("Fake level:").is_none());
}

fn click_at(h: &mut Harness<'_, NavesApp>, pos: egui::Pos2) {
    h.hover_at(pos);
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        });
        h.run_steps(1);
    }
    h.run_steps(2);
}

#[test]
fn tool_events_arrive_in_metres_from_the_map() {
    let root = tempfile::tempdir().unwrap();
    let dir = project(root.path());
    let mut h = state_harness(app(root.path(), &dir).with_extra_level(&FAKE_LEVEL));
    h.run_steps(2);
    while !matches!(h.state().heightmap, HeightmapState::Ready(_)) {
        h.step();
        std::thread::yield_now();
    }
    h.key_press(egui::Key::Num6);
    h.run_steps(3);
    h.key_press(egui::Key::T);
    h.run_steps(3);
    take_tool_events();
    let pos = h.state().seen_rect.center();
    click_at(&mut h, pos);
    let events = take_tool_events();
    assert!(
        events.iter().any(|e| matches!(e, ViewEvent::Click { .. })),
        "{events:?}"
    );
}

#[test]
fn tool_events_arrive_in_metres_from_either_view() {
    let root = tempfile::tempdir().unwrap();
    let dir = project(root.path());
    let (fake, handle) = FakeViewport::new();
    let views: Vec<Box<dyn Viewport>> = vec![Box::new(MapViewport::default()), Box::new(fake)];
    let mut h = state_harness(
        app(root.path(), &dir)
            .with_extra_level(&FAKE_LEVEL)
            .with_views(views),
    );
    while !matches!(h.state().heightmap, HeightmapState::Ready(_)) {
        h.step();
        std::thread::yield_now();
    }
    h.key_press(egui::Key::Num6);
    h.run_steps(3);
    h.key_press(egui::Key::T);
    h.run_steps(3);
    h.state_mut().views.switch();
    take_tool_events();
    let at = WorldPoint { x: 12.0, y: 34.0 };
    handle.borrow_mut().queued.push(ViewEvent::Click {
        at,
        modifiers: Modifiers::NONE,
        on: Pointed::flat(at),
    });
    h.run_steps(3);
    assert_eq!(
        take_tool_events(),
        [ViewEvent::Click {
            at,
            modifiers: Modifiers::NONE,
            on: Pointed::flat(at)
        }]
    );
    assert!(
        h.state().selection.is_none(),
        "an active tool does not select"
    );
}

#[test]
fn hovering_a_row_keeps_it_interactive() {
    let root = tempfile::tempdir().unwrap();
    let mut h = started(root.path());
    h.get_by_label("Small house").hover();
    h.run_steps(2);
    assert_eq!(
        h.state().hovered_row.as_deref(),
        Some("house.small"),
        "a palette row must sense hover: the design system's list item is interactive"
    );
}

#[test]
fn the_panel_stays_under_the_palette() {
    let root = tempfile::tempdir().unwrap();
    let h = started(root.path());
    assert!(h.query_by_label("Small house").is_some());
    let y = |label: &str| h.get_by_label(label).rect().min.y;
    assert!(y("Small house") < y("The panel of the fake level."));
}

#[test]
fn picking_an_item_switches_to_its_tool() {
    let root = tempfile::tempdir().unwrap();
    let mut h = started(root.path());
    h.get_by_label("Bunker").click();
    h.run_steps(3);
    assert_eq!(tool(&h), ToolId::COMPOSITION);
    assert_eq!(h.state().item.as_deref(), Some("bunker"));
}

#[test]
fn another_tool_can_be_picked_after() {
    let root = tempfile::tempdir().unwrap();
    let mut h = started(root.path());
    h.get_by_label("Small house").click();
    h.run_steps(3);
    assert_eq!(tool(&h), ToolId::ADD);
    h.key_press_modifiers(Modifiers::SHIFT, egui::Key::C);
    h.run_steps(3);
    assert_eq!(tool(&h), ToolId::COMPOSITION);
    assert_eq!(h.state().item.as_deref(), Some("house.small"));
}

#[test]
fn ctrl_f_focuses_the_search_and_letters_then_type() {
    let root = tempfile::tempdir().unwrap();
    let mut h = started(root.path());
    h.key_press_modifiers(Modifiers::CTRL, egui::Key::F);
    h.run_steps(3);
    h.key_press(egui::Key::W);
    h.run_steps(2);
    h.get_by_role(Role::TextInput).type_text("big");
    h.run_steps(3);
    assert_eq!(tool(&h), ToolId::SELECT, "typing is typing");
    assert!(h.query_by_label("Big house").is_some());
    assert!(h.query_by_label("Small house").is_none());
}

fn item(id: &str, name: &str, group: &str) -> PaletteItem {
    PaletteItem {
        id: id.to_string(),
        name: name.to_string(),
        group: group.to_string(),
        thumbnail: crate::gui::palette::Thumbnail::Swatch([1, 2, 3]),
        kind: crate::gui::palette::ItemKind::Preset,
        default_tool: ToolId::ADD,
        source: crate::gui::palette::ItemSource::Game,
        fits: vec![Level::Buildings],
        size_m: None,
        detail: None,
        tags: vec![],
        meta: None,
    }
}

#[test]
fn search_filters_by_name_and_group() {
    let items = vec![
        item("a", "Small house", "Residential"),
        item("b", "Bunker", "Military"),
    ];
    let names =
        |s: &str| -> Vec<&str> { filter(&items, s).iter().map(|i| i.id.as_str()).collect() };
    assert_eq!(names(""), ["a", "b"]);
    assert_eq!(names("HOUSE"), ["a"]);
    assert_eq!(names("milit"), ["b"]);
    assert_eq!(names("zzz"), [] as [&str; 0]);
}

#[test]
fn last_used_comes_first() {
    let root = tempfile::tempdir().unwrap();
    let mut h = started(root.path());
    h.get_by_label("Bunker").click();
    h.run_steps(3);
    let y = |label: &str, h: &Harness<'_, NavesApp>| {
        h.get_all_by_label(label).next().unwrap().rect().min.y
    };
    // the bunker is listed under Last used above its group, and so before the houses
    assert!(y("Bunker", &h) < y("Small house", &h));
    assert!(h.query_by_label("Last used").is_some());
}

#[test]
fn groups_are_in_stable_order() {
    let root = tempfile::tempdir().unwrap();
    let h = started(root.path());
    let y = |label: &str| h.get_by_label(label).rect().min.y;
    assert!(
        y("Military") < y("Residential"),
        "alphabetical, not in order of arrival"
    );
}

#[test]
fn each_item_says_what_it_is() {
    let root = tempfile::tempdir().unwrap();
    let mut h = started(root.path());
    // the kind is no longer a word in the row (the second line is for the file name); the tooltip says it
    assert_eq!(h.query_all_by_label("Single model").count(), 0);
    h.get_by_label("Small house").hover();
    h.run_steps(6);
    assert!(
        h.query_by_label("Preset. From the game").is_some(),
        "the tooltip says what the item is and where it comes from"
    );
}

#[test]
fn the_level_is_the_fake_one() {
    let root = tempfile::tempdir().unwrap();
    let h = started(root.path());
    assert_eq!(h.state().panel.active, Level::Buildings);
}

#[test]
fn an_idle_tool_is_readable_on_the_panel() {
    // the letter and the word of a tool that is not active were black: unreadable on the dark panel
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let ctx = egui::Context::default();
        crate::gui::theme::apply_theme(&ctx, choice);
        let visuals = ctx.global_style().visuals.clone();
        let (letter, word) = crate::gui::rail::tool_ink(false, &visuals);
        for ink in [letter, word] {
            assert!(
                crate::gui::theme::contrast(ink, visuals.panel_fill) >= 7.0,
                "{choice:?}: {ink:?} on {:?}",
                visuals.panel_fill
            );
        }
    }
}

fn ids(items: &[PaletteItem], s: &str) -> Vec<String> {
    filter(items, s).iter().map(|i| i.id.clone()).collect()
}

#[test]
fn words_match_in_any_order() {
    let mut curve = item("c", "Curve R 25, 15°", "Pieces");
    curve.detail = Some("asf2_6_25_15.p3d".to_string());
    let items = vec![curve, item("s", "Straight 12.5 m", "Pieces")];
    assert_eq!(ids(&items, "15 curve"), ["c"]);
    assert_eq!(ids(&items, "curve 15"), ["c"]);
    assert_eq!(ids(&items, "R 25"), ["c"]);
    assert_eq!(ids(&items, "°"), ["c"]);
    assert_eq!(ids(&items, "\\"), Vec::<String>::new());
}

#[test]
fn all_words_must_match() {
    let items = vec![item("c", "Curve R 25", "Pieces")];
    assert_eq!(ids(&items, "curve bridge"), Vec::<String>::new());
}

#[test]
fn name_matches_rank_above_group_matches() {
    let mut tagged = item("t", "Alpha", "Zeta");
    tagged.tags = vec!["Bridge"];
    let items = vec![
        item("g", "Other", "Houses"),
        tagged,
        item("n", "Big house", "Zzz"),
    ];
    assert_eq!(ids(&items, "house"), ["n", "g"]);
    assert_eq!(ids(&items, "bridge"), ["t"]);
    assert_eq!(
        crate::gui::palette::search_rank(&items[0], "house"),
        Some(1)
    );
    assert_eq!(
        crate::gui::palette::search_rank(&items[1], "bridge"),
        Some(2)
    );
    assert_eq!(
        crate::gui::palette::search_rank(&items[2], "house"),
        Some(0)
    );
}

#[test]
fn blank_search_shows_all() {
    let items = vec![item("a", "A", "G"), item("b", "B", "G")];
    assert_eq!(ids(&items, "   "), ["a", "b"]);
    assert_eq!(ids(&items, ""), ["a", "b"]);
}

#[test]
fn search_matches_file_names_with_backslashes() {
    // built as the catalogue builds its items: the path is in the id, the second line is the bare file name
    let id = "model.dz\\structures\\roads\\asf2\\asf2_6konec.p3d";
    let mut cap = item(id, "End", "Pieces, asphalt");
    cap.detail = Some("asf2_6konec".to_string());
    let items = vec![cap, item("s", "Straight", "Pieces, asphalt")];
    for query in [
        "asf2_6 konec",
        "asf2\\asf2_6konec",
        "asf2/asf2_6konec",
        "asf2_6konec.p3d",
        "asf2/asf2_6konec.p3d",
    ] {
        assert_eq!(ids(&items, query), [id], "{query}");
    }
}
