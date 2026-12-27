// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The corner of the map top right: the compass rose of the 3D view, the switch under it between models and plain
//! boxes, and the whole-map button of the map.

use std::time::Instant;

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use naves_core::prefs::Preferences;

use super::built::Setup;
use super::stand_ins::{HOUSE, boxes, in_3d as with_the_game, place};
use super::*;
use crate::gui::viewport::model_library::ModelLibrary;
use crate::gui::viewport::{GpuInfo, ViewFocus, WorldPoint, default_views};

fn gpu() -> GpuInfo {
    GpuInfo {
        format: eframe::wgpu::TextureFormat::Rgba8Unorm,
        depth: eframe::wgpu::TextureFormat::Depth24Plus,
    }
}

fn run_until(harness: &mut Harness<'_, NavesApp>, done: impl Fn(&NavesApp) -> bool) {
    let deadline = Instant::now() + crate::gui::testing::HANG_GUARD;
    while !done(harness.state()) {
        assert!(Instant::now() < deadline, "timed out waiting for the GUI");
        harness.step();
        std::thread::yield_now();
    }
}

fn ready(app: &NavesApp) -> bool {
    matches!(app.heightmap, HeightmapState::Ready(_))
}

/// The app with the map ready, switched to the 3D view.
fn in_3d(root: &Path) -> Harness<'static, NavesApp> {
    let dir = project(root);
    let app = app(root, &dir).with_views(default_views(Some(gpu())));
    let mut h = state_harness(app);
    run_until(&mut h, ready);
    h.run_steps(3);
    h.key_press_modifiers(egui::Modifiers::CTRL, egui::Key::Tab);
    h.run_steps(3);
    assert_eq!(h.state().views.active().name(), "3D view");
    h
}

#[test]
fn the_2d_map_has_a_whole_map_button() {
    let root = tempfile::tempdir().unwrap();
    let dir = project(root.path());
    let mut h = state_harness(app(root.path(), &dir));
    run_until(&mut h, ready);
    h.run_steps(2);
    assert!(
        h.query_by_label("Show the whole map").is_some(),
        "the map has no whole-map button"
    );
    assert!(
        h.query_by_label("View from above").is_none(),
        "the map has the presets of the 3D view"
    );
}

#[test]
fn the_whole_map_button_names_its_key() {
    let root = tempfile::tempdir().unwrap();
    let dir = project(root.path());
    let mut h = state_harness(app(root.path(), &dir));
    run_until(&mut h, ready);
    h.run_steps(2);
    let at = h.get_by_label("Show the whole map").rect().center();
    h.hover_at(at);
    // the tooltip waits half a second before it shows
    h.run_steps(40);
    assert!(
        h.query_by_label_contains("Show the whole map (Shift+F)")
            .is_some(),
        "the tooltip does not name the key of the whole map"
    );
}

#[test]
fn the_3d_view_has_five_preset_buttons() {
    let root = tempfile::tempdir().unwrap();
    let h = in_3d(root.path());
    for words in [
        "View from the north",
        "View from the east",
        "View from the south",
        "View from the west",
        "View from above",
    ] {
        assert!(
            h.query_by_label(words).is_some(),
            "the rose has no button for {words}"
        );
    }
    assert!(
        h.query_by_label("Show the whole map").is_none(),
        "the 3D view has the whole-map button of the map"
    );
}

#[test]
fn pressing_view_from_above_turns_the_camera_down() {
    let root = tempfile::tempdir().unwrap();
    let mut h = in_3d(root.path());
    h.get_by_label("View from above").click();
    h.run_steps(3);
    let camera = h.state().views.active().camera().expect("a camera");
    let pitch = camera.pitch.to_degrees();
    assert!(pitch < -88.0, "it does not look down from above: {pitch}°");
}

#[test]
fn the_empty_corners_of_the_rose_belong_to_the_map() {
    let root = tempfile::tempdir().unwrap();
    let h = in_3d(root.path());
    let rect = h.state().seen_rect;
    // the middle of the top left cell of the rose, and of the bottom right one
    for corner in [
        egui::pos2(rect.right() - 8.0 - 84.0 + 14.0, rect.top() + 8.0 + 14.0),
        egui::pos2(rect.right() - 22.0, rect.top() + 8.0 + 70.0),
    ] {
        let layer = h.ctx.layer_id_at(corner);
        assert!(
            layer.is_none_or(|l| l.order != egui::Order::Foreground),
            "an area of the rose takes the clicks in its empty corner at {corner:?}: {layer:?}"
        );
    }
}

#[test]
fn the_whole_map_button_resets_the_2d_view() {
    let root = tempfile::tempdir().unwrap();
    let dir = project(root.path());
    let mut h = state_harness(app(root.path(), &dir));
    run_until(&mut h, ready);
    h.run_steps(2);
    let size = h.state().form.project.map_size_m();
    let rect = h.state().seen_rect;
    let press = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Middle,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    h.hover_at(rect.center());
    h.run_steps(1);
    h.event(press(rect.center(), true));
    h.run_steps(1);
    h.hover_at(rect.center() + egui::vec2(180.0, 120.0));
    h.run_steps(2);
    h.event(press(rect.center() + egui::vec2(180.0, 120.0), false));
    h.run_steps(2);
    let away = h.state().views.active().focus().expect("a focus");
    assert!(
        (away.center.x - size / 2.0).abs() > 10.0 || (away.center.y - size / 2.0).abs() > 10.0,
        "the drag did not pan away from the middle: {away:?}"
    );
    h.get_by_label("Show the whole map").click();
    h.run_steps(3);
    let focus = h.state().views.active().focus().expect("a focus");
    for (what, got) in [("x", focus.center.x), ("y", focus.center.y)] {
        assert!(
            (got - size / 2.0).abs() <= 1.0,
            "the centre {what} is {got}, not {}: {focus:?}",
            size / 2.0
        );
    }
    assert!(
        (focus.span_m - size).abs() <= 1.0,
        "the span is {} m, not {size} m",
        focus.span_m
    );
}

// ---- the switch between models and plain boxes ----

/// The library of models of the 3D view.
fn library(app: &NavesApp) -> Option<&ModelLibrary> {
    app.views.active().model_library()
}

/// Looks at the middle of the test map from close enough that what stands there fills the picture.
fn look_at(s: &mut Setup, (x, y): (f64, f64), span_m: f64) {
    let focus = ViewFocus {
        center: WorldPoint { x, y },
        span_m,
    };
    s.h.state_mut().views.active_mut().set_focus(focus);
    s.h.run_steps(2);
}

#[test]
fn the_button_is_in_the_3d_view_only() {
    let root = tempfile::tempdir().unwrap();
    let dir = project(root.path());
    let mut h = state_harness(app(root.path(), &dir));
    run_until(&mut h, ready);
    h.run_steps(2);
    assert!(
        h.query_by_role_and_label(Role::Button, "Models").is_none(),
        "the map has the Models switch of the 3D view"
    );
    drop(h);
    let root = tempfile::tempdir().unwrap();
    let h = in_3d(root.path());
    let switch = h.get_by_role_and_label(Role::Button, "Models").rect();
    let under = h.get_by_label("View from the south").rect();
    let (west, east) = (
        h.get_by_label("View from the west").rect(),
        h.get_by_label("View from the east").rect(),
    );
    assert!(
        (switch.left() - west.left()).abs() <= 0.5 && (switch.right() - east.right()).abs() <= 0.5,
        "the switch is {switch:?}, not as wide as the rose from {west:?} to {east:?}"
    );
    let gap = switch.top() - under.bottom();
    assert!(
        (gap - 4.0).abs() <= 0.5,
        "the switch is {gap} px under the rose, not 4"
    );
    // the four pixels between the rose and the switch belong to the map
    let between = egui::pos2(switch.center().x, under.bottom() + gap / 2.0);
    let layer = h.ctx.layer_id_at(between);
    assert!(
        layer.is_none_or(|l| l.order != egui::Order::Foreground),
        "the switch takes the clicks {gap} px above it at {between:?}: {layer:?}"
    );
}

#[test]
fn the_switch_is_kept_and_repaints() {
    let root = tempfile::tempdir().unwrap();
    let dir = project(root.path());
    let path = root.path().join("config/naves").join("settings.toml");
    let app = app(root.path(), &dir)
        .with_preferences(path.clone())
        .with_views(default_views(Some(gpu())));
    let mut h = state_harness(app);
    run_until(&mut h, ready);
    h.run_steps(3);
    h.key_press_modifiers(egui::Modifiers::CTRL, egui::Key::Tab);
    h.run_steps(3);
    assert_eq!(h.state().views.active().name(), "3D view");
    // the frame that shows the boxes has to come without a move of the mouse: egui asks for one of its own while
    // the pointer sends events, so only the cause says who wants it
    h.get_by_role_and_label(Role::Button, "Models").click();
    // the click is taken in the pass of the release, and its causes are those of the pass after it
    h.step();
    h.step();
    let causes = h.ctx.repaint_causes();
    assert!(
        causes
            .iter()
            .any(|cause| cause.file.ends_with("view_presets.rs")),
        "the switch asks for no frame of its own: {causes:?}"
    );
    assert!(
        Preferences::load(&path).unwrap().map.plain_boxes,
        "the switch is not written to the settings file"
    );
    h.get_by_role_and_label(Role::Button, "Models").click();
    h.run_steps(1);
    assert!(
        !Preferences::load(&path).unwrap().map.plain_boxes,
        "the switch is not written again"
    );
    let written = std::fs::read_to_string(&path).unwrap();
    assert!(
        !written.contains("plain_boxes"),
        "the switch that is on is written: {written}"
    );
}

#[test]
fn without_models_nothing_is_read_and_every_object_is_a_box() {
    let mut s = with_the_game();
    look_at(&mut s, (700.0, 640.0), 60.0);
    // the view reads its catalogue again with the boxes wanted: the threads of the models are never started
    let app = s.h.state_mut();
    app.prefs.map.plain_boxes = true;
    app.reload_models();
    step_until_settled(&mut s.h);
    assert!(
        library(s.h.state()).is_some(),
        "the catalogue of the models is not read"
    );
    let key = place(&mut s.h, HOUSE, (700.0, 640.0), |_| {});
    s.h.run_steps(6);
    let asked = library(s.h.state()).expect("a library").asked();
    assert!(
        asked.is_empty(),
        "a model is read while the boxes are wanted: {asked:?}"
    );
    assert!(
        !library(s.h.state()).expect("a library").is_reading(),
        "a thread reads a model while the boxes are wanted"
    );
    let scene = s.h.state().views.active().scene().expect("a scene");
    let scene = scene.read().unwrap();
    assert!(
        scene.models.is_empty(),
        "the scene shows models while the boxes are wanted: {:?}",
        scene.models.keys().collect::<Vec<_>>()
    );
    drop(scene);
    let drawn = boxes(&s.h);
    let house = drawn.get(&key).expect("the house is not drawn as a box");
    assert!(
        house.model.is_some(),
        "the house has no model path, so an empty choice would say nothing"
    );
}

#[test]
fn switched_on_again_they_come_back() {
    let mut s = with_the_game();
    look_at(&mut s, (700.0, 640.0), 60.0);
    let key = place(&mut s.h, HOUSE, (700.0, 640.0), |_| {});
    let named = boxes(&s.h)[&key]
        .model
        .clone()
        .expect("the house is a model");
    run_until(&mut s.h, |app| {
        let scene = app.views.active().scene().expect("a scene");
        let scene = scene.read().unwrap();
        scene.models.contains_key(&*named)
    });
    // nothing is read any more when the boxes come
    run_until(&mut s.h, |app| {
        library(app).is_none_or(|library| !library.is_reading())
    });
    s.h.run_steps(2);
    let read = library(s.h.state()).expect("a library").asked().len();
    s.h.state_mut().prefs.map.plain_boxes = true;
    s.h.run_steps(1);
    {
        let scene = s.h.state().views.active().scene().expect("a scene");
        let scene = scene.read().unwrap();
        assert!(
            scene.models.is_empty(),
            "the models stay while the boxes are wanted: {:?}",
            scene.models.keys().collect::<Vec<_>>()
        );
    }
    // on again: what the memory still holds shows in the frame after the switch, and nothing is read again
    s.h.state_mut().prefs.map.plain_boxes = false;
    s.h.run_steps(1);
    {
        let scene = s.h.state().views.active().scene().expect("a scene");
        let scene = scene.read().unwrap();
        assert!(
            scene.models.contains_key(&*named),
            "the model that was read is not back in the frame after the switch"
        );
    }
    assert_eq!(
        library(s.h.state()).expect("a library").asked().len(),
        read,
        "the model is read again"
    );
}
