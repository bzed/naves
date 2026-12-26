// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The terrain brushes: Raise and Lower, Smooth and Flatten, their size and strength keys, the stage switch and
//! the ring on the map.

use egui::{Key, Modifiers};
use naves_core::edits::{BrushTool, Stage, TerrainEdits};
use naves_core::prefs::{Preferences, default_path};

use super::edit::wait_for_the_session;
use super::*;
use crate::gui::edit::overlay::{Dash, OverlayShape};
use crate::gui::shortcuts::ToolId;
use crate::gui::testing::{FakeHandle, FakeViewport};
use crate::gui::viewport::{Pointed, ViewEvent, ViewFocus, Viewport, WorldPoint};
use crate::gui::worker::HeightmapState;

fn at(x: f64, y: f64) -> WorldPoint {
    WorldPoint { x, y }
}

struct Setup {
    h: Harness<'static, NavesApp>,
    fake: FakeHandle,
    dir: PathBuf,
    settings: PathBuf,
    _root: tempfile::TempDir,
}

fn setup() -> Setup {
    let root = tempfile::tempdir().unwrap();
    let dir = with_roads(root.path());
    let settings = default_path(&root.path().join("config/naves"));
    let mut app = app(root.path(), &dir).with_preferences(settings.clone());
    wait_for_the_session(&mut app);
    let (fake, handle) = FakeViewport::new();
    let views: Vec<Box<dyn Viewport>> = vec![Box::new(fake)];
    let mut h = state_harness(app.with_views(views));
    step_until(&mut h, |h| {
        matches!(h.state().heightmap, HeightmapState::Ready(_))
    });
    step_until_settled(&mut h);
    handle.borrow_mut().focus = Some(ViewFocus {
        center: at(650.0, 550.0),
        span_m: 100.0,
    });
    h.run_steps(3);
    let mut s = Setup {
        h,
        fake: handle,
        dir,
        settings,
        _root: root,
    };
    s.key(Key::Num1);
    s
}

impl Setup {
    fn key(&mut self, key: Key) {
        self.h.key_press(key);
        self.h.run_steps(3);
    }

    fn key_with(&mut self, modifiers: Modifiers, key: Key) {
        self.h.key_press_modifiers(modifiers, key);
        self.h.run_steps(3);
    }

    fn send(&mut self, events: &[ViewEvent]) {
        self.fake.borrow_mut().queued.extend_from_slice(events);
        self.h.run_steps(3);
    }

    fn drag(&mut self, from: (f64, f64), to: (f64, f64), modifiers: Modifiers) {
        self.send(&[
            ViewEvent::Press {
                at: at(from.0, from.1),
                modifiers,
                on: Pointed::flat(at(from.0, from.1)),
            },
            ViewEvent::Drag {
                at: at(to.0, to.1),
                modifiers,
                on: Pointed::flat(at(to.0, to.1)),
            },
            ViewEvent::Release {
                at: at(to.0, to.1),
                modifiers,
                on: Pointed::flat(at(to.0, to.1)),
            },
        ]);
    }

    /// Clicks a segment of the stage switch: the status line's is the lowest one.
    fn switch(&mut self, word: &str) {
        let node = self
            .h
            .query_all_by_label(word)
            .max_by(|a, b| a.rect().min.y.total_cmp(&b.rect().min.y))
            .unwrap();
        node.click();
        self.h.run_steps(3);
    }

    fn saved(&self) -> TerrainEdits {
        TerrainEdits::load(&self.dir).unwrap()
    }

    fn prefs(&self) -> Preferences {
        Preferences::load(&self.settings).unwrap()
    }

    fn app(&self) -> &NavesApp {
        self.h.state()
    }

    /// The scale that turns the brush's real metres into map metres.
    fn scale(&self) -> f64 {
        self.app().form.project.scale.horizontal
    }

    fn circles(&self) -> Vec<(WorldPoint, f64, Dash)> {
        self.app()
            .overlay_shapes()
            .into_iter()
            .filter_map(|s| match s {
                OverlayShape::Circle {
                    at, radius_m, dash, ..
                } => Some((at, radius_m, dash)),
                _ => None,
            })
            .collect()
    }
}

#[test]
fn a_drag_is_one_stroke() {
    let mut s = setup();
    s.key(Key::B);
    assert_eq!(s.app().tool, ToolId::BRUSH);
    s.drag((600.0, 600.0), (660.0, 600.0), Modifiers::NONE);
    let saved = s.saved();
    assert_eq!(saved.strokes.len(), 1);
    let stroke = &saved.strokes[0];
    assert_eq!(stroke.tool, BrushTool::Raise);
    assert!(stroke.points.len() >= 4, "{}", stroke.points.len());
    assert!((stroke.radius_m - 20.0).abs() < 1e-9);
    assert!((stroke.strength - 2.0).abs() < 1e-9);
    assert_eq!(stroke.stage, Stage::Ground);
    // the points are along the drag, one every radius / 4 map metres at most
    let frame = s.app().edit.session().unwrap().source.frame.clone();
    let xs: Vec<(f64, f64)> = stroke
        .points
        .iter()
        .map(|&(lat, lon)| frame.to_map(lat, lon).unwrap())
        .collect();
    assert!((xs[0].0 - 600.0).abs() < 0.01 && (xs[xs.len() - 1].0 - 660.0).abs() < 0.01);
    let spacing = 20.0 * s.scale() / 4.0;
    for w in xs.windows(2) {
        assert!((w[1].0 - w[0].0).hypot(w[1].1 - w[0].1) <= spacing + 0.01);
    }
    s.key_with(Modifiers::CTRL, Key::Z);
    assert_eq!(s.saved().strokes.len(), 0);
}

#[test]
fn a_click_is_a_stroke_of_one_point() {
    let mut s = setup();
    s.key(Key::B);
    s.send(&[ViewEvent::Click {
        at: at(620.0, 610.0),
        modifiers: Modifiers::NONE,
        on: Pointed::flat(at(620.0, 610.0)),
    }]);
    let saved = s.saved();
    assert_eq!(saved.strokes.len(), 1);
    assert_eq!(saved.strokes[0].points.len(), 1);
}

#[test]
fn a_click_that_cannot_be_placed_on_the_map_is_reported_and_stores_nothing() {
    let mut s = setup();
    s.key(Key::B);
    s.send(&[ViewEvent::Click {
        at: at(f64::NAN, 610.0),
        modifiers: Modifiers::NONE,
        on: Pointed::flat(at(f64::NAN, 610.0)),
    }]);
    assert_eq!(s.saved().strokes.len(), 0);
    assert!(
        s.app()
            .edit_problems
            .iter()
            .any(|p| p.message.contains("The edit cannot be made")),
        "{:?}",
        s.app().edit_problems
    );
}

#[test]
fn shift_lowers() {
    let mut s = setup();
    s.key(Key::B);
    s.drag((600.0, 600.0), (640.0, 600.0), Modifiers::SHIFT);
    assert_eq!(s.saved().strokes[0].tool, BrushTool::Lower);
}

#[test]
fn r_smooths_and_t_flattens() {
    let mut s = setup();
    s.key(Key::R);
    assert_eq!(s.app().tool, ToolId::SMOOTH);
    s.drag((600.0, 600.0), (640.0, 600.0), Modifiers::NONE);
    s.key(Key::T);
    assert_eq!(s.app().tool, ToolId::FLATTEN);
    s.drag((600.0, 620.0), (640.0, 620.0), Modifiers::NONE);
    let saved = s.saved();
    assert_eq!(saved.strokes.len(), 2);
    assert_eq!(saved.strokes[0].tool, BrushTool::Smooth);
    assert_eq!(saved.strokes[1].tool, BrushTool::Flatten);
    assert!((saved.strokes[0].strength - 0.5).abs() < 1e-9);
}

#[test]
fn brackets_change_the_radius_and_the_prefs_keep_it() {
    let mut s = setup();
    s.key(Key::B);
    s.key(Key::Period);
    s.key(Key::Period);
    assert!((s.app().prefs.map.brush.radius_m - 31.25).abs() < 1e-9);
    assert!((s.prefs().map.brush.radius_m - 31.25).abs() < 1e-9);
    s.key(Key::Comma);
    assert!((s.app().prefs.map.brush.radius_m - 25.0).abs() < 1e-9);
    s.drag((600.0, 600.0), (640.0, 600.0), Modifiers::NONE);
    assert!((s.saved().strokes[0].radius_m - 25.0).abs() < 1e-9);
    for _ in 0..40 {
        s.key(Key::Period);
    }
    assert!((s.app().prefs.map.brush.radius_m - 500.0).abs() < 1e-9);
    for _ in 0..60 {
        s.key(Key::Comma);
    }
    assert!((s.app().prefs.map.brush.radius_m - 0.5).abs() < 1e-9);
}

#[test]
fn ctrl_brackets_change_the_strength() {
    let mut s = setup();
    s.key(Key::B);
    s.key_with(Modifiers::CTRL, Key::Period);
    assert!((s.app().prefs.map.brush.raise_m - 2.5).abs() < 1e-9);
    assert!((s.app().prefs.map.brush.strength - 0.5).abs() < 1e-9);
    s.key_with(Modifiers::CTRL, Key::Comma);
    s.key_with(Modifiers::CTRL, Key::Comma);
    assert!((s.app().prefs.map.brush.raise_m - 1.6).abs() < 1e-9);
    assert!((s.prefs().map.brush.raise_m - 1.6).abs() < 1e-9);
    // Smooth and Flatten have a share that stops at 1
    s.key(Key::R);
    s.key_with(Modifiers::CTRL, Key::Period);
    assert!((s.app().prefs.map.brush.strength - 0.625).abs() < 1e-9);
    for _ in 0..5 {
        s.key_with(Modifiers::CTRL, Key::Period);
    }
    assert!((s.app().prefs.map.brush.strength - 1.0).abs() < 1e-9);
    assert!((s.app().prefs.map.brush.raise_m - 1.6).abs() < 1e-9);
    // Raise and Lower stop at 50 m
    s.key(Key::B);
    for _ in 0..30 {
        s.key_with(Modifiers::CTRL, Key::Period);
    }
    assert!((s.app().prefs.map.brush.raise_m - 50.0).abs() < 1e-9);
}

#[test]
fn the_stage_switch_sets_the_next_stroke() {
    let mut s = setup();
    s.key(Key::B);
    assert_eq!(s.app().stage, Stage::Ground);
    s.switch("Finish");
    assert_eq!(s.app().stage, Stage::Finish);
    s.switch("Ground");
    assert_eq!(s.app().stage, Stage::Ground, "no stroke");
    s.switch("Finish");
    s.drag((600.0, 600.0), (640.0, 600.0), Modifiers::NONE);
    assert_eq!(s.saved().strokes[0].stage, Stage::Finish);
    s.switch("Ground");
    assert_eq!(s.app().stage, Stage::Ground);
    s.drag((600.0, 620.0), (640.0, 620.0), Modifiers::NONE);
    assert_eq!(s.saved().strokes[1].stage, Stage::Ground);
}

#[test]
fn the_status_line_says_what_the_brush_does() {
    let mut s = setup();
    s.key(Key::B);
    assert!(
        s.h.query_by_label(
            "Raise: drag to raise the ground, Shift lowers. Radius 20 m, 2.0 m (, . and Ctrl+, .)"
        )
        .is_some()
    );
    s.key(Key::R);
    assert!(
        s.h.query_by_label_contains("Smooth: drag to even out the ground.")
            .is_some()
    );
    assert!(s.h.query_by_label_contains("strength 50 %").is_some());
    s.key(Key::T);
    assert!(s.h.query_by_label_contains("Flatten: drag").is_some());
}

#[test]
fn the_brush_ring_follows_the_pointer() {
    let mut s = setup();
    assert_eq!(s.circles().len(), 0);
    s.key(Key::B);
    s.send(&[ViewEvent::Hover {
        at: at(640.0, 580.0),
        on: Pointed::flat(at(640.0, 580.0)),
    }]);
    let circles = s.circles();
    assert_eq!(circles.len(), 2, "outer and inner ring");
    let r = 20.0 * s.scale();
    assert!((circles[0].1 - r).abs() < 1e-9);
    assert!((circles[1].1 - r / 2.0).abs() < 1e-9);
    assert!(circles.iter().all(|c| c.0 == at(640.0, 580.0)));
    assert_eq!(circles[0].2, Dash::Solid);
    assert_eq!(circles[1].2, Dash::Dotted);
    // Shift lowers: the outer ring is dashed
    s.h.event(egui::Event::ModifiersChanged(Modifiers::SHIFT));
    s.h.run_steps(3);
    assert_eq!(s.circles()[0].2, Dash::Dashed);
    s.h.event(egui::Event::ModifiersChanged(Modifiers::NONE));
    s.h.run_steps(3);
    assert_eq!(s.circles()[0].2, Dash::Solid);
    // and it follows the radius
    s.key(Key::Period);
    assert!((s.circles()[0].1 - 25.0 * s.scale()).abs() < 1e-9);
    // it goes with the pointer and with the tool
    s.send(&[ViewEvent::Left]);
    assert_eq!(s.circles().len(), 0);
    s.send(&[ViewEvent::Hover {
        at: at(640.0, 580.0),
        on: Pointed::flat(at(640.0, 580.0)),
    }]);
    s.key(Key::Escape);
    assert_eq!(s.circles().len(), 0);
}

#[test]
fn brush_keys_do_nothing_without_a_brush() {
    let mut s = setup();
    assert_eq!(s.app().tool, ToolId::SELECT);
    s.key(Key::Period);
    s.key_with(Modifiers::CTRL, Key::Period);
    assert!((s.app().prefs.map.brush.radius_m - 20.0).abs() < 1e-9);
    assert!((s.app().prefs.map.brush.raise_m - 2.0).abs() < 1e-9);
    assert!(!s.settings.exists());
}

#[test]
fn the_rail_has_the_brushes_and_the_ramp() {
    let mut s = setup();
    for word in ["B Brush", "R Smooth", "T Flatten", "Shift+R Ramp"] {
        assert!(s.h.query_by_label(word).is_some(), "{word}");
    }
    s.h.get_by_label("Shift+R Ramp").click();
    s.h.run_steps(3);
    assert_eq!(s.app().item.as_deref(), Some("earthwork.ramp"));
    assert_eq!(s.app().tool, ToolId::LINE);
}

#[test]
fn the_map_tab_has_the_brush_defaults() {
    let root = tempfile::tempdir().unwrap();
    let dir = with_roads(root.path());
    let settings = default_path(&root.path().join("config/naves"));
    std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
    std::fs::write(&settings, "[map.brush]\nradius_m = 0.0\nstrength = 0.25\n").unwrap();
    let app = app(root.path(), &dir).with_preferences(settings);
    let mut h = state_harness(app);
    step_until_settled(&mut h);
    assert!((h.state().prefs.map.brush.radius_m - 20.0).abs() < 1e-9);
    assert!((h.state().prefs.map.brush.strength - 0.25).abs() < 1e-9);
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Settings")
        .click();
    h.run_steps(8);
    h.get_by_role_and_label(egui::accesskit::Role::Tab, "Map")
        .click();
    h.run_steps(3);
    assert!(h.query_by_label("Terrain brushes").is_some());
    assert!(h.query_by_label("Smooth and flatten strength").is_some());
    assert!(
        h.query_by_label_contains("The brush radius in the settings is not usable")
            .is_some()
    );
}

/// Turns the wheel up (positive) or down with `modifiers` held.
fn wheel(s: &mut Setup, delta: f32, modifiers: Modifiers) {
    s.h.event(egui::Event::ModifiersChanged(modifiers));
    s.h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, delta),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
        modifiers,
    });
    s.h.run_steps(3);
    s.h.event(egui::Event::ModifiersChanged(Modifiers::NONE));
    s.h.run_steps(2);
}

#[test]
fn alt_and_the_wheel_change_the_radius_and_ctrl_the_strength() {
    let mut s = setup();
    s.key(Key::B);
    s.send(&[ViewEvent::Hover {
        at: at(640.0, 580.0),
        on: Pointed::flat(at(640.0, 580.0)),
    }]);
    wheel(&mut s, 10.0, Modifiers::ALT);
    assert!((s.app().prefs.map.brush.radius_m - 25.0).abs() < 1e-9);
    wheel(&mut s, -10.0, Modifiers::ALT);
    assert!((s.app().prefs.map.brush.radius_m - 20.0).abs() < 1e-9);
    wheel(&mut s, 10.0, Modifiers::CTRL);
    assert!((s.app().prefs.map.brush.raise_m - 2.5).abs() < 1e-9);
    wheel(&mut s, -10.0, Modifiers::CTRL);
    assert!((s.app().prefs.map.brush.raise_m - 2.0).abs() < 1e-9);
    // the plain wheel zooms, and does not touch the brush
    wheel(&mut s, 10.0, Modifiers::NONE);
    assert!((s.app().prefs.map.brush.radius_m - 20.0).abs() < 1e-9);
}
