// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The item selector: what fits, the two scopes, the level chip and the shared thumbnail scale.

use egui::Key;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use naves_core::prefs::{Preferences, SelectorScope, default_path};

use super::*;
use crate::gui::levels::Level;
use crate::gui::palette::{
    Scope, THUMB_COLUMN_PX, THUMB_PX_PER_M, Thumbnail, in_scope, thumbnail_size,
};
use crate::gui::shortcuts::ToolId;
use crate::gui::testing::FAKE_LEVEL;

/// The fake level (6) is active; the settings live below `root`.
fn started(root: &Path) -> (Harness<'static, NavesApp>, PathBuf) {
    let dir = project(root);
    let path = default_path(&root.join("config/naves"));
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let app = app(root, &dir)
        .with_extra_level(&FAKE_LEVEL)
        .with_preferences(path.clone());
    let mut h = state_harness(app);
    step_until_settled(&mut h);
    h.key_press(Key::Num6);
    h.run_steps(3);
    (h, path)
}

fn everything(h: &mut Harness<'_, NavesApp>) {
    h.get_by_label("Everything").click();
    h.run_steps(3);
}

#[test]
fn the_scope_switch_is_named_after_the_level() {
    let root = tempfile::tempdir().unwrap();
    let (h, _) = started(root.path());
    assert!(h.query_by_label("Buildings").is_some());
    assert!(h.query_by_label("Everything").is_some());
    assert!(h.query_by_label("This level").is_none());
}

#[test]
fn level_scope_shows_what_fits() {
    let root = tempfile::tempdir().unwrap();
    let (h, _) = started(root.path());
    assert!(h.query_by_label("Small house").is_some());
    assert!(h.query_by_label("Fake road").is_none());
}

#[test]
fn everything_shows_all_with_the_band_chip() {
    let root = tempfile::tempdir().unwrap();
    let (mut h, _) = started(root.path());
    everything(&mut h);
    assert!(h.query_by_label("Small house").is_some());
    // only the rows in view are laid out, and the Roads items are far down: narrow the list
    h.state_mut().palette.search = "fake road".to_string();
    h.run_steps(3);
    assert!(h.query_by_label("Fake road").is_some());
    assert!(
        h.query_all_by_role_and_label(egui::accesskit::Role::Label, "4 Roads and paths")
            .next()
            .is_some(),
        "the Roads item carries the chip of level 4"
    );
    assert!(
        h.query_by_role_and_label(egui::accesskit::Role::Label, "6 Buildings")
            .is_none(),
        "an item of the active level has no chip"
    );
}

#[test]
fn an_item_of_another_level_keeps_the_active_level() {
    let root = tempfile::tempdir().unwrap();
    let (mut h, _) = started(root.path());
    everything(&mut h);
    // the Roads level has many items of its own now: narrow the list so that the row is in view
    h.state_mut().palette.search = "fake road".to_string();
    h.run_steps(3);
    h.get_by_label("Fake road").click();
    h.run_steps(3);
    assert_eq!(h.state().panel.active, Level::Buildings);
    assert_eq!(h.state().item_level, Some(Level::Roads));
    assert_eq!(h.state().tool, ToolId::ADD);
    // the rail and the keys know the tools of the item's level too
    assert!(h.state().has_tool(ToolId::SELECT));
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert_eq!(h.state().tool, ToolId::SELECT);
    assert_eq!(h.state().item_level, None);
}

#[test]
fn an_item_of_the_level_leaves_no_item_level() {
    let root = tempfile::tempdir().unwrap();
    let (mut h, _) = started(root.path());
    h.get_by_label("Small house").click();
    h.run_steps(3);
    assert_eq!(h.state().item_level, None);
}

#[test]
fn the_scope_is_kept_per_level() {
    let root = tempfile::tempdir().unwrap();
    let (mut h, path) = started(root.path());
    everything(&mut h);
    h.key_press(Key::Num4);
    h.run_steps(3);
    h.key_press(Key::Num6);
    h.run_steps(3);
    h.state_mut().palette.search = "fake road".to_string();
    h.run_steps(3);
    assert!(h.query_by_label("Fake road").is_some(), "still Everything");
    let saved = Preferences::load(&path).unwrap();
    assert_eq!(
        saved.map.selector_scope.get("level.buildings"),
        Some(&SelectorScope::Everything)
    );
    assert_eq!(saved.map.selector_scope.len(), 1);
    // and back
    h.get_by_label("Buildings").click();
    h.run_steps(3);
    assert!(h.query_by_label("Fake road").is_none());
    assert!(
        Preferences::load(&path)
            .unwrap()
            .map
            .selector_scope
            .is_empty()
    );
}

#[test]
fn search_spans_the_scope() {
    let root = tempfile::tempdir().unwrap();
    let (mut h, _) = started(root.path());
    let search = |h: &mut Harness<'_, NavesApp>| {
        h.state_mut().palette.search = "fake road".to_string();
        h.run_steps(3);
    };
    search(&mut h);
    assert!(h.query_by_label("Fake road").is_none(), "Level scope");
    everything(&mut h);
    assert!(h.query_by_label("Fake road").is_some(), "Everything");
    assert!(h.query_by_label("Small house").is_none());
}

#[test]
fn everything_lists_the_level_first_then_the_stack_order() {
    let root = tempfile::tempdir().unwrap();
    let dir = project(root.path());
    let app = app(root.path(), &dir).with_extra_level(&FAKE_LEVEL);
    let items = (FAKE_LEVEL.items)(&app);
    let ids = |level, scope| -> Vec<String> {
        in_scope(&items, level, scope)
            .iter()
            .map(|i| i.id.clone())
            .collect()
    };
    assert_eq!(ids(Level::Roads, Scope::Level), ["road.fake"]);
    assert_eq!(
        ids(Level::Buildings, Scope::Level),
        ["house.small", "house.big", "bunker"]
    );
    // the level's own first, by group then name; then Roads
    assert_eq!(
        ids(Level::Buildings, Scope::Everything),
        ["bunker", "house.big", "house.small", "road.fake"]
    );
    // seen from Roads: Roads first, then Buildings
    assert_eq!(
        ids(Level::Roads, Scope::Everything),
        ["road.fake", "bunker", "house.big", "house.small"]
    );
}

#[test]
fn thumbnails_share_one_scale() {
    assert!((THUMB_PX_PER_M - 2.0).abs() < f32::EPSILON);
    let line = |width_m| Thumbnail::Line {
        width_m,
        rgb: [200, 200, 200],
    };
    assert!((thumbnail_size(&line(12.0)).y - 24.0).abs() < 1e-4);
    assert!((thumbnail_size(&line(5.0)).y - 10.0).abs() < 1e-4);
    assert!((thumbnail_size(&line(5.0)).x - THUMB_COLUMN_PX).abs() < 1e-4);
    let footprint = Thumbnail::Footprint {
        outline: vec![(-20.0, -3.0), (20.0, -3.0), (20.0, 3.0), (-20.0, 3.0)],
    };
    let size = thumbnail_size(&footprint);
    assert!((size.x - THUMB_COLUMN_PX).abs() < 1e-4, "40 m is clipped");
    assert!((size.y - 12.0).abs() < 1e-4);
    let short = Thumbnail::Footprint {
        outline: vec![(-6.0, -2.0), (6.0, -2.0), (6.0, 2.0), (-6.0, 2.0)],
    };
    assert!((thumbnail_size(&short).x - 24.0).abs() < 1e-4);
}

/// The app on the Roads level with the items list shown.
fn on_roads(root: &Path) -> Harness<'static, NavesApp> {
    let dir = project(root);
    let mut h = state_harness(app(root, &dir));
    step_until_settled(&mut h);
    h.key_press(Key::Num4);
    h.run_steps(3);
    h
}

#[test]
fn the_items_are_built_once_per_frame() {
    let root = tempfile::tempdir().unwrap();
    let mut h = on_roads(root.path());
    let before = h.state().items_built;
    h.step();
    assert_eq!(h.state().items_built - before, 1);
}

#[test]
fn everything_keeps_the_road_classes_widest_first() {
    let root = tempfile::tempdir().unwrap();
    let mut h = on_roads(root.path());
    everything(&mut h);
    let items = h.state_mut().items();
    let listed = in_scope(&items, Level::Roads, Scope::Everything);
    let classes: Vec<&str> = listed
        .iter()
        .filter(|i| i.kind == crate::gui::palette::ItemKind::LineClass)
        .map(|i| i.id.as_str())
        .collect();
    let expected: Vec<String> = crate::gui::levels::roads::ROAD_CLASSES
        .iter()
        .map(|c| format!("roads.class.{}", c.id))
        .collect();
    assert_eq!(classes, expected);
}

#[test]
fn the_size_column_clears_the_scroll_bar() {
    let root = tempfile::tempdir().unwrap();
    let h = on_roads(root.path());
    let size = h.get_all_by_label("12 m").next().expect("a 12 m item");
    let right = size.rect().right();
    // the search field spans the scroll area, so its right edge is where the scroll bar ends
    let area_right = h
        .get_by_role(egui::accesskit::Role::TextInput)
        .rect()
        .right();
    let spacing = &h.ctx.global_style().spacing.scroll;
    let bar = spacing.bar_width + spacing.bar_outer_margin;
    assert!(
        right <= area_right - bar + 0.5,
        "size ends at {right}, scroll bar starts at {}",
        area_right - bar
    );
}

/// The Roads level with the game's road pieces read, and the settings below `root`.
fn on_roads_with_pieces(root: &Path) -> (Harness<'static, NavesApp>, PathBuf) {
    on_roads_with_pieces_folding(root, &[])
}

/// The same with `folded` folded from the start, so that the groups below them are in view.
fn on_roads_with_pieces_folding(
    root: &Path,
    folded: &[&str],
) -> (Harness<'static, NavesApp>, PathBuf) {
    let dir = with_roads(root);
    let path = default_path(&root.join("config/naves"));
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    if !folded.is_empty() {
        let mut prefs = Preferences::default();
        prefs.map.folded.insert(
            "4".into(),
            folded.iter().map(|g| (*g).to_string()).collect(),
        );
        prefs.save(&path).unwrap();
    }
    let mut app = app(root, &dir).with_preferences(path.clone());
    wait_for_the_catalog(&mut app);
    (open_roads(app), path)
}

fn open_roads(app: NavesApp) -> Harness<'static, NavesApp> {
    let mut h = state_harness(app);
    step_until_settled(&mut h);
    h.key_press(Key::Num4);
    h.run_steps(3);
    h
}

fn wait_for_the_catalog(app: &mut NavesApp) {
    let deadline = std::time::Instant::now() + crate::gui::testing::HANG_GUARD;
    while app.catalog_job.is_some() {
        assert!(std::time::Instant::now() < deadline, "timed out");
        app.poll_background();
        std::thread::yield_now();
    }
}

/// The first item of `group` in the list.
fn first_of(h: &mut Harness<'_, NavesApp>, group: &str) -> crate::gui::palette::PaletteItem {
    let items = h.state_mut().items();
    items.iter().find(|i| i.group == group).unwrap().clone()
}

#[test]
fn a_group_header_shows_its_count_and_folds() {
    let root = tempfile::tempdir().unwrap();
    let (mut h, _) = on_roads_with_pieces(root.path());
    let item = first_of(&mut h, "Bridges");
    assert!(h.query_by_label(&item.name).is_some(), "open at first");
    assert!(
        h.query_by_label("(5)").is_some(),
        "the header shows how many"
    );
    h.get_by_label("Bridges").click();
    h.run_steps(3);
    assert!(h.query_by_label(&item.name).is_none(), "folded");
    assert!(h.query_by_label("(5)").is_some(), "the count stays");
    h.get_by_label("Bridges").click();
    h.run_steps(3);
    assert!(h.query_by_label(&item.name).is_some(), "open again");
}

#[test]
fn folding_is_kept_per_level_in_the_settings() {
    let root = tempfile::tempdir().unwrap();
    let (mut h, path) = on_roads_with_pieces(root.path());
    h.get_by_label("Bridges").click();
    h.run_steps(3);
    let saved = Preferences::load(&path).unwrap();
    assert!(saved.map.folded["4"].contains("Bridges"), "{saved:?}");
    assert_eq!(saved.map.folded.len(), 1, "no other level");
    // the same settings, a new app: still folded
    let dir = root.path().join("proj");
    let mut again = app(root.path(), &dir).with_preferences(path);
    wait_for_the_catalog(&mut again);
    let mut h = open_roads(again);
    let item = first_of(&mut h, "Bridges");
    assert!(h.query_by_label(&item.name).is_none());
    assert!(h.query_by_label("(5)").is_some());
    // another level is not affected by a group of the same name
    h.key_press(Key::Num6);
    h.run_steps(3);
    assert!(!h.state().prefs.map.folded.contains_key("6"));
}

#[test]
fn big_groups_start_folded() {
    let root = tempfile::tempdir().unwrap();
    // what is above the pieces starts folded too, so that their headers are in view
    let (mut h, path) = on_roads_with_pieces_folding(root.path(), &["Roads", "Paths", "Bridges"]);
    let straight = first_of(&mut h, "Pieces, asphalt");
    assert!(
        h.query_all_by_label(&straight.name).next().is_none(),
        "15 items: folded"
    );
    assert!(h.query_all_by_label("(15)").next().is_some());
    assert!(Preferences::load(&path).unwrap().map.unfolded.is_empty());
    h.get_by_label("Pieces, asphalt").click();
    h.run_steps(3);
    assert!(
        h.query_all_by_label(&straight.name).next().is_some(),
        "the user opened it"
    );
    let saved = Preferences::load(&path).unwrap();
    assert!(saved.map.unfolded["4"].contains("Pieces, asphalt"));
    assert_eq!(saved.map.folded["4"].len(), 3, "what was folded stays");
    // a search shows what it finds, folded or not
    h.get_by_label("Pieces, asphalt").click();
    h.run_steps(3);
    h.state_mut().palette.search = straight.name.clone();
    h.run_steps(3);
    assert!(h.query_all_by_label(&straight.name).next().is_some());
}

#[test]
fn kind_chips_filter_a_group() {
    let root = tempfile::tempdir().unwrap();
    let (mut h, _) = on_roads_with_pieces_folding(root.path(), &["Roads", "Paths", "Bridges"]);
    assert!(
        h.query_by_label("Curve").is_none(),
        "no chips while the group is folded"
    );
    h.get_by_label("Pieces, asphalt").click();
    h.run_steps(3);
    for chip in ["Straight", "Curve"] {
        assert!(h.query_by_label(chip).is_some(), "{chip}");
    }
    assert!(h.query_by_label("T junction").is_none(), "only its kinds");
    let pieces: Vec<_> = {
        let items = h.state_mut().items();
        items
            .iter()
            .filter(|i| i.group == "Pieces, asphalt")
            .cloned()
            .collect()
    };
    let straight = pieces.iter().find(|i| i.tags == ["Straight"]).unwrap();
    let curve = pieces.iter().find(|i| i.tags == ["Curve"]).unwrap();
    h.get_by_label("Curve").click();
    h.run_steps(3);
    assert!(h.query_by_label(&curve.name).is_some());
    assert!(h.query_by_label(&straight.name).is_none(), "narrowed");
    // another group is not narrowed
    assert_eq!(h.state().palette.filters.len(), 1);
    let curves = pieces.iter().filter(|i| i.tags == ["Curve"]).count();
    let count = format!("({curves})");
    // the count is the one in the row of the group's own header: another group may hold as many
    let row = h.get_by_label("Pieces, asphalt").rect();
    assert!(
        h.query_all_by_label(&count).any(|node| {
            let rect = node.rect();
            rect.center().y >= row.top() && rect.center().y <= row.bottom()
        }),
        "the count follows"
    );
    // the chip again lifts the filter
    h.get_by_label("Curve").click();
    h.run_steps(3);
    assert!(h.state().palette.filters.is_empty());
    // the list may still be taking in what a background job read: the row comes once it settled
    step_until(&mut h, |h| h.query_by_label(&straight.name).is_some());
}

#[test]
fn a_group_with_one_kind_has_no_chips() {
    let root = tempfile::tempdir().unwrap();
    let (mut h, _) = on_roads_with_pieces(root.path());
    assert!(h.query_by_label("Bridge").is_none());
    assert!(h.query_by_label("Straight").is_none());
    h.state_mut().palette.search = "Bridge".to_string();
    h.run_steps(3);
    assert!(
        h.query_all_by_label("Bridge").next().is_none(),
        "one kind is no choice"
    );
}

#[test]
fn folded_groups_that_are_gone_are_dropped() {
    let root = tempfile::tempdir().unwrap();
    let dir = with_roads(root.path());
    let path = default_path(&root.path().join("config/naves"));
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut prefs = Preferences::default();
    prefs.map.folded.insert(
        "4".into(),
        ["Bridges".into(), "No such group".into()].into(),
    );
    prefs
        .map
        .unfolded
        .insert("4".into(), ["Also gone".into()].into());
    prefs.save(&path).unwrap();
    let mut app = app(root.path(), &dir).with_preferences(path.clone());
    wait_for_the_catalog(&mut app);
    let _h = open_roads(app);
    let saved = Preferences::load(&path).unwrap();
    assert_eq!(saved.map.folded["4"].len(), 1, "{saved:?}");
    assert!(saved.map.folded["4"].contains("Bridges"));
    assert!(saved.map.unfolded.is_empty());
}

/// `per` synthetic models in each of `groups`, all fitting the Roads level.
fn synthetic(groups: &[&str], per: usize) -> Vec<crate::gui::palette::PaletteItem> {
    use crate::gui::palette::{ItemKind, ItemSource, PaletteItem};
    groups
        .iter()
        .flat_map(|group| {
            (0..per).map(move |n| PaletteItem {
                id: format!("synthetic.{group}.{n:04}"),
                name: format!("{} item {n:04}", &group[..1]),
                group: (*group).to_string(),
                thumbnail: Thumbnail::Line {
                    width_m: 4.0,
                    rgb: [90, 90, 90],
                },
                kind: ItemKind::Model,
                default_tool: ToolId::ADD,
                source: ItemSource::Game,
                fits: vec![Level::Roads],
                size_m: None,
                detail: None,
                tags: Vec::new(),
                meta: None,
            })
        })
        .collect()
}

/// The Roads level with `items` added to its list and their groups open.
fn on_roads_with(
    root: &Path,
    items: Vec<crate::gui::palette::PaletteItem>,
    open: &[&str],
) -> Harness<'static, NavesApp> {
    let mut h = on_roads(root);
    h.state_mut().extra_items = items;
    h.state_mut()
        .prefs
        .map
        .unfolded
        .insert("4".into(), open.iter().map(|g| (*g).to_string()).collect());
    h.run_steps(3);
    h
}

#[test]
fn only_visible_rows_are_laid_out() {
    let root = tempfile::tempdir().unwrap();
    let h = on_roads_with(root.path(), synthetic(&["Synthetic"], 2000), &["Synthetic"]);
    let laid_out = h.state().palette_rows_laid_out;
    assert!(laid_out > 0, "something is drawn");
    assert!(laid_out < 80, "{laid_out} rows laid out for 2000 items");
    assert!(
        h.query_by_label("S item 1999").is_none(),
        "far below the view"
    );
}

#[test]
fn the_index_jumps_to_a_group() {
    let root = tempfile::tempdir().unwrap();
    let mut h = on_roads_with(
        root.path(),
        synthetic(&["Alpha", "Bravo", "Charlie", "Zulu"], 25),
        &["Alpha", "Bravo", "Charlie", "Zulu"],
    );
    assert!(h.query_by_label("Zulu").is_none(), "far below the view");
    h.get_by_label("Jump to Zulu").click();
    h.run_steps(30);
    assert!(
        h.query_by_label("Zulu").is_some(),
        "the header is on screen"
    );
    assert!(h.query_by_label("Z item 0000").is_some());
}

#[test]
fn up_and_down_move_the_highlight() {
    let root = tempfile::tempdir().unwrap();
    let mut h = on_roads(root.path());
    h.ctx.memory_mut(|m| {
        m.request_focus(crate::gui::palette_list::list_id());
    });
    h.run_steps(2);
    let class = |n: usize| {
        format!(
            "roads.class.{}",
            crate::gui::levels::roads::ROAD_CLASSES[n].id
        )
    };
    h.key_press(Key::ArrowDown);
    h.run_steps(3);
    assert_eq!(h.state().palette.highlight, Some(class(0)));
    h.key_press(Key::ArrowDown);
    h.run_steps(3);
    assert_eq!(h.state().palette.highlight, Some(class(1)));
    assert_eq!(
        h.state().outlined_row.as_deref(),
        Some(class(1).as_str()),
        "drawn with the active outline"
    );
    h.key_press(Key::ArrowUp);
    h.run_steps(3);
    assert_eq!(h.state().palette.highlight, Some(class(0)));
    h.key_press(Key::ArrowDown);
    h.run_steps(3);
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert_eq!(h.state().item, Some(class(1)));
    let items = h.state_mut().items();
    let want = items
        .iter()
        .find(|i| i.id == class(1))
        .unwrap()
        .default_tool;
    assert_eq!(h.state().tool, want, "as picking it with the mouse does");
}

#[test]
fn typing_in_the_list_searches() {
    let root = tempfile::tempdir().unwrap();
    let mut h = on_roads(root.path());
    h.ctx.memory_mut(|m| {
        m.request_focus(crate::gui::palette_list::list_id());
    });
    h.run_steps(2);
    h.event(egui::Event::Text("cur".into()));
    h.run_steps(4);
    assert_eq!(h.state().palette.search, "cur");
    assert!(
        h.get_by_role(egui::accesskit::Role::TextInput).is_focused(),
        "the search field has the keyboard"
    );
}

#[test]
fn tab_reaches_the_list() {
    let root = tempfile::tempdir().unwrap();
    let mut h = on_roads(root.path());
    h.get_by_role(egui::accesskit::Role::TextInput).click();
    h.run_steps(2);
    for _ in 0..12 {
        if crate::gui::palette_list::list_has_focus(&h.ctx) {
            break;
        }
        h.key_press(Key::Tab);
        h.run_steps(2);
    }
    assert!(crate::gui::palette_list::list_has_focus(&h.ctx));
}

#[test]
fn text_typed_in_the_list_keeps_its_order() {
    let root = tempfile::tempdir().unwrap();
    let mut h = on_roads(root.path());
    h.get_by_role(egui::accesskit::Role::TextInput).click();
    h.run_steps(2);
    h.event(egui::Event::Text("a".into()));
    h.run_steps(2);
    for _ in 0..12 {
        if crate::gui::palette_list::list_has_focus(&h.ctx) {
            break;
        }
        h.key_press(Key::Tab);
        h.run_steps(2);
    }
    assert!(crate::gui::palette_list::list_has_focus(&h.ctx));
    h.event(egui::Event::Text("m".into()));
    h.run_steps(3);
    h.event(egui::Event::Text("x".into()));
    h.run_steps(3);
    assert_eq!(h.state().palette.search, "amx");
}

#[test]
fn up_and_down_work_after_a_click_on_a_row() {
    let root = tempfile::tempdir().unwrap();
    let mut h = on_roads(root.path());
    h.get_by_label("Primary").click();
    h.run_steps(3);
    h.key_press(Key::ArrowDown);
    h.run_steps(3);
    assert!(crate::gui::palette_list::list_focused(&h.ctx));
    assert!(
        !crate::gui::palette_list::list_has_focus(&h.ctx),
        "a click leaves the letters to the map"
    );
    assert_eq!(
        h.state().palette.highlight.as_deref(),
        Some("roads.class.secondary"),
        "the highlight starts at the clicked item"
    );
}

#[test]
fn down_after_a_click_scrolls_to_rows_below_the_view() {
    let root = tempfile::tempdir().unwrap();
    let mut h = on_roads_with(root.path(), synthetic(&["Synthetic"], 200), &["Synthetic"]);
    h.get_by_label("Primary").click();
    h.run_steps(3);
    for _ in 0..60 {
        h.key_press(Key::ArrowDown);
        h.run_steps(2);
    }
    h.run_steps(5);
    let id = h.state().palette.highlight.clone().unwrap();
    let name = h
        .state_mut()
        .items()
        .iter()
        .find(|i| i.id == id)
        .unwrap()
        .name
        .clone();
    assert!(
        name.contains("item"),
        "the highlight went into the synthetic group: {name}"
    );
    assert!(
        h.query_by_label(&name).is_some(),
        "{name} is scrolled into view"
    );
}

#[test]
fn a_thumbnail_cut_off_at_the_top_or_bottom_fades_too() {
    use crate::gui::palette::cut_off;
    let wide: Vec<(f32, f32)> = vec![(-12.0, -4.0), (12.0, -4.0), (12.0, 4.0), (-12.0, 4.0)];
    assert!(!cut_off(wide.iter().copied(), 36.0));
    let long_to_the_right: Vec<(f32, f32)> = vec![(-20.0, 0.0), (20.0, 0.0)];
    assert!(cut_off(long_to_the_right.iter().copied(), 36.0));
    let tall: Vec<(f32, f32)> = vec![(0.0, -12.0), (0.0, 12.0)];
    assert!(
        cut_off(tall.iter().copied(), 36.0),
        "24 m is 48 px in a 36 px row"
    );
}

#[test]
fn folds_survive_a_catalog_that_cannot_be_read() {
    let root = tempfile::tempdir().unwrap();
    let dir = with_roads(root.path());
    let path = default_path(&root.path().join("config/naves"));
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut prefs = Preferences::default();
    prefs
        .map
        .folded
        .insert("4".into(), ["Bridges".into(), "Junctions".into()].into());
    prefs.save(&path).unwrap();
    let mut app = NavesApp::open(
        &dir,
        Box::new(|| Err("dayzmake is not installed".to_string())),
    )
    .unwrap()
    .with_preferences(path.clone());
    wait_for_the_catalog(&mut app);
    assert!(app.catalog.is_none(), "the read failed");
    let mut h = open_roads(app);
    h.run_steps(5);
    let saved = Preferences::load(&path).unwrap();
    assert_eq!(
        saved.map.folded["4"].len(),
        2,
        "the choices stay for when the catalogue reads again: {saved:?}"
    );
}

#[test]
fn a_model_path_finds_a_catalog_item() {
    use crate::gui::palette::filter;
    let root = tempfile::tempdir().unwrap();
    let (mut h, _) = on_roads_with_pieces(root.path());
    let items = h.state_mut().items();
    let item = items
        .iter()
        .find(|i| i.id.starts_with("model.") && i.group.starts_with("Pieces"))
        .expect("the catalogue has pieces");
    let path = item.id.strip_prefix("model.").unwrap();
    assert!(path.contains('\\'), "a real model path: {path}");
    let file = path.rsplit('\\').next().unwrap();
    let stem = file.strip_suffix(".p3d").unwrap_or(file);
    let folder = path.rsplit('\\').nth(1).unwrap();
    for query in [
        format!("{folder}\\{stem}"),
        format!("{folder}/{stem}"),
        format!("{folder}/{file}"),
        file.to_string(),
        path.to_string(),
        path.replace('\\', "/"),
    ] {
        let found = filter(items.iter(), &query);
        assert!(
            found.iter().any(|i| i.id == item.id),
            "`{query}` finds {path}"
        );
    }
}

#[test]
fn earthwork_shapes_are_a_section_of_their_own() {
    let root = tempfile::tempdir().unwrap();
    let dir = project(root.path());
    let mut h = state_harness(app(root.path(), &dir));
    step_until_settled(&mut h);
    h.key_press(Key::Num1);
    h.run_steps(3);
    let section = h.query_by_role_and_label(egui::accesskit::Role::Button, "Earthwork shapes");
    assert!(section.is_some(), "the section is there");
    assert!(
        h.query_by_label("Pad").is_none(),
        "folded, and not in the item list"
    );
    h.get_by_label("Earthwork shapes").click();
    h.run_steps(3);
    assert!(h.query_by_label("Pad").is_some(), "the section opens");
    h.get_by_label("Pad").click();
    h.run_steps(3);
    assert_eq!(h.state().item.as_deref(), Some("earthwork.pad"));
    assert_eq!(h.state().tool, ToolId::AREA);
}
