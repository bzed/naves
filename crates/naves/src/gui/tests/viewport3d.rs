// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The 3D view in the shell. The paint callback is built but never run here (there is no GPU in the harness):
//! everything the view reports comes from the camera and the CPU picking.

use egui_kittest::Harness;

use super::*;
use crate::gui::viewport::{GpuInfo, ViewEvent, default_views};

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

/// The app with the map ready, switched to the 3D view.
fn in_3d(root: &Path, invert: bool) -> Harness<'static, NavesApp> {
    let dir = project(root);
    let mut app = app(root, &dir).with_views(default_views(Some(gpu())));
    app.prefs.map.invert_zoom = invert;
    let mut h = state_harness(app);
    run_until(&mut h, |a| matches!(a.heightmap, HeightmapState::Ready(_)));
    h.run_steps(3);
    h.key_press_modifiers(egui::Modifiers::CTRL, egui::Key::Tab);
    h.run_steps(3);
    assert_eq!(h.state().views.active().name(), "3D view");
    h
}

fn camera(h: &Harness<'_, NavesApp>) -> naves_render::Camera {
    h.state().views.active().camera().expect("a camera")
}

fn press(
    h: &mut Harness<'_, NavesApp>,
    button: egui::PointerButton,
    pos: egui::Pos2,
    m: egui::Modifiers,
    down: bool,
) {
    h.event(egui::Event::PointerButton {
        pos,
        button,
        pressed: down,
        modifiers: m,
    });
}

/// Drags `button` from the centre of the view by `by` pixels, with `m` held.
fn drag_by(
    h: &mut Harness<'_, NavesApp>,
    button: egui::PointerButton,
    by: egui::Vec2,
    m: egui::Modifiers,
) {
    let from = h.state().seen_rect.center();
    h.event(egui::Event::ModifiersChanged(m));
    h.hover_at(from);
    h.run_steps(1);
    press(h, button, from, m, true);
    h.run_steps(1);
    h.hover_at(from + by);
    h.run_steps(2);
    press(h, button, from + by, m, false);
    h.run_steps(2);
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
    h.run_steps(1);
}

#[test]
fn ctrl_tab_opens_the_3d_view_at_the_same_place() {
    let root = tempfile::tempdir().unwrap();
    let dir = project(root.path());
    let mut app = app(root.path(), &dir).with_views(default_views(Some(gpu())));
    app.prefs.map.invert_zoom = false;
    let mut h = state_harness(app);
    run_until(&mut h, |a| matches!(a.heightmap, HeightmapState::Ready(_)));
    h.run_steps(3);
    let here = h.state().views.active().focus().unwrap();
    h.key_press_modifiers(egui::Modifiers::CTRL, egui::Key::Tab);
    h.run_steps(3);
    assert_eq!(h.state().views.active().name(), "3D view");
    let there = h.state().views.active().focus().unwrap();
    let off = ((there.center.x - here.center.x).powi(2) + (there.center.y - here.center.y).powi(2))
        .sqrt();
    assert!(off < 1.0, "the centre moved {off} m: {here:?} {there:?}");
    assert!(
        (there.span_m / here.span_m - 1.0).abs() < 0.05,
        "{here:?} {there:?}"
    );
}

#[test]
fn a_click_in_3d_reports_the_ground_point() {
    let root = tempfile::tempdir().unwrap();
    let mut h = in_3d(root.path(), false);
    let focus = h.state().views.active().focus().unwrap();
    let pos = h.state().seen_rect.center();
    h.state_mut().seen_events.clear();
    h.hover_at(pos);
    h.run_steps(1);
    press(
        &mut h,
        egui::PointerButton::Primary,
        pos,
        egui::Modifiers::NONE,
        true,
    );
    h.run_steps(1);
    press(
        &mut h,
        egui::PointerButton::Primary,
        pos,
        egui::Modifiers::NONE,
        false,
    );
    h.run_steps(2);
    let at = h
        .state()
        .seen_events
        .iter()
        .find_map(|e| match e {
            ViewEvent::Click { at, .. } => Some(*at),
            _ => None,
        })
        .expect("a click was reported");
    let off = ((at.x - focus.center.x).powi(2) + (at.y - focus.center.y).powi(2)).sqrt();
    assert!(off < 1.0, "{at:?} is {off} m from {:?}", focus.center);
}

#[test]
fn a_right_drag_looks_around() {
    let root = tempfile::tempdir().unwrap();
    let mut h = in_3d(root.path(), false);
    let before = camera(&h);
    drag_by(
        &mut h,
        egui::PointerButton::Secondary,
        egui::vec2(80.0, 0.0),
        egui::Modifiers::NONE,
    );
    let after = camera(&h);
    assert!(
        (after.yaw - before.yaw).abs() > 0.05,
        "{before:?} {after:?}"
    );
    assert_eq!(after.eye, before.eye, "looking does not move the eye");
}

#[test]
fn alt_left_drag_orbits() {
    let root = tempfile::tempdir().unwrap();
    let mut h = in_3d(root.path(), false);
    let before = camera(&h);
    h.state_mut().seen_events.clear();
    drag_by(
        &mut h,
        egui::PointerButton::Primary,
        egui::vec2(80.0, 0.0),
        egui::Modifiers::ALT,
    );
    let after = camera(&h);
    assert!((after.yaw - before.yaw).abs() > 0.05, "it turns");
    assert!(
        (after.eye - before.eye).length() > 1.0,
        "and the eye circles the point"
    );
    assert!(
        !h.state()
            .seen_events
            .iter()
            .any(|e| matches!(e, ViewEvent::Press { .. } | ViewEvent::Drag { .. })),
        "the tools get nothing"
    );
}

#[test]
fn a_left_drag_goes_to_the_tools() {
    let root = tempfile::tempdir().unwrap();
    let mut h = in_3d(root.path(), false);
    let before = camera(&h);
    h.state_mut().seen_events.clear();
    drag_by(
        &mut h,
        egui::PointerButton::Primary,
        egui::vec2(60.0, 0.0),
        egui::Modifiers::NONE,
    );
    let events = &h.state().seen_events;
    for want in ["press", "drag", "release"] {
        let found = events.iter().any(|e| match want {
            "press" => matches!(e, ViewEvent::Press { .. }),
            "drag" => matches!(e, ViewEvent::Drag { .. }),
            _ => matches!(e, ViewEvent::Release { .. }),
        });
        assert!(found, "no {want} in {events:?}");
    }
    assert_eq!(camera(&h), before, "the camera stays where it was");
}

#[test]
fn holding_w_flies_forward() {
    let root = tempfile::tempdir().unwrap();
    let mut h = in_3d(root.path(), false);
    let before = camera(&h);
    h.key_down(egui::Key::W);
    h.run_steps(10);
    h.key_up(egui::Key::W);
    h.run_steps(2);
    let after = camera(&h);
    let moved = after.eye - before.eye;
    assert!(
        moved.length() > 1.0,
        "the eye did not move: {before:?} {after:?}"
    );
    assert!(
        moved.dot(before.direction()) > 0.0,
        "it moved backwards: {moved:?}"
    );
}

#[test]
fn the_invert_setting_turns_the_wheel_around_in_3d() {
    let towards = |invert: bool| {
        let root = tempfile::tempdir().unwrap();
        let mut h = in_3d(root.path(), invert);
        let before = camera(&h);
        let pos = h.state().seen_rect.center();
        h.hover_at(pos);
        h.run_steps(1);
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, 120.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers: egui::Modifiers::NONE,
        });
        h.run_steps(8);
        let after = camera(&h);
        (after.eye - before.eye).dot(before.direction())
    };
    let (normal, inverted) = (towards(false), towards(true));
    assert!(normal > 1.0, "the wheel up moves closer: {normal}");
    assert!(inverted < -1.0, "inverted it moves away: {inverted}");
}

/// A ground that rises half a metre for every metre east.
struct Slope(f64);

impl naves_render::Ground for Slope {
    fn height(&self, x: f64, _y: f64) -> f64 {
        self.0 * x
    }
    fn pick(&self, _ray: &naves_render::Ray) -> Option<naves_render::DVec3> {
        None
    }
}

fn above_the_south() -> (naves_render::Camera, egui::Rect) {
    let camera = naves_render::Camera {
        eye: naves_render::DVec3::new(100.0, 40.0, 90.0),
        yaw: 0.0,
        pitch: -0.7,
        ..naves_render::Camera::default()
    };
    (
        camera,
        egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(800.0, 600.0)),
    )
}

#[test]
fn the_brush_circle_lies_on_the_ground_in_3d() {
    use crate::gui::viewport::WorldPoint;
    use crate::gui::viewport::terrain::{ground_runs, screen_of};
    let (camera, rect) = above_the_south();
    let at = WorldPoint { x: 100.0, y: 100.0 };
    let ring = crate::gui::edit::brush::ring_points(at, 20.0);
    let on_slope = ground_runs(&camera, rect, &Slope(0.5), &ring);
    let on_plane = ground_runs(&camera, rect, &Slope(0.0), &ring);
    assert_eq!(on_slope.len(), 1, "one unbroken run");
    // sampled every 2 m or finer: the circle is about 125 m long
    assert!(on_slope[0].len() >= 60, "{} points", on_slope[0].len());
    // the first point is the east end of the circle, on the slope 0.3 m above it
    let want = screen_of(
        &camera,
        rect,
        naves_render::DVec3::new(120.0, 100.0, 0.5 * 120.0 + 0.3),
    )
    .unwrap();
    let got = on_slope[0][0];
    assert!((got - want).length() < 0.05, "{got:?} is not {want:?}");
    // and the slope, not a plane, decides where the rest goes
    let apart = on_slope[0]
        .iter()
        .zip(&on_plane[0])
        .map(|(a, b)| (*a - *b).length())
        .fold(0.0_f32, f32::max);
    assert!(apart > 5.0, "the slope moved the circle by only {apart} px");
}

#[test]
fn markers_behind_the_camera_are_not_drawn() {
    use crate::gui::viewport::WorldPoint;
    use crate::gui::viewport::terrain::{ground_runs, screen_of};
    let (camera, rect) = above_the_south();
    let behind = naves_render::DVec3::new(100.0, -200.0, 0.0);
    assert_eq!(screen_of(&camera, rect, behind), None);
    let ahead = naves_render::DVec3::new(100.0, 120.0, 0.0);
    assert!(screen_of(&camera, rect, ahead).is_some());
    // a path wholly behind the camera leaves nothing; one that passes it is cut in two
    let all_behind = [
        WorldPoint { x: 90.0, y: -200.0 },
        WorldPoint {
            x: 110.0,
            y: -200.0,
        },
    ];
    let g = Slope(0.0);
    assert!(
        ground_runs(&camera, rect, &g, &all_behind)
            .iter()
            .all(Vec::is_empty)
    );
    let through = [
        WorldPoint { x: 100.0, y: 150.0 },
        WorldPoint {
            x: 100.0,
            y: -300.0,
        },
        WorldPoint { x: 100.0, y: 160.0 },
    ];
    let runs: Vec<_> = ground_runs(&camera, rect, &g, &through)
        .into_iter()
        .filter(|r| !r.is_empty())
        .collect();
    assert_eq!(runs.len(), 2, "{runs:?}");
}
