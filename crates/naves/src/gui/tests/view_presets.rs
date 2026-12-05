// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The corner of the map top right: the compass rose of the 3D view and the whole-map button of the map.

use std::time::Instant;

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

use super::*;
use crate::gui::viewport::{GpuInfo, default_views};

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
