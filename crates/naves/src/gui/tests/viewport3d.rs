// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The 3D view in the shell. The paint callback is built but never run here (there is no GPU in the harness):
//! everything the view reports comes from the camera and the CPU picking.

use egui_kittest::Harness;
use naves_render::ViewPreset;

use super::*;
use crate::gui::viewport::{GpuInfo, Pointed, ViewEvent, ViewKind, WorldPoint, default_views};

pub(super) fn gpu() -> GpuInfo {
    GpuInfo {
        format: eframe::wgpu::TextureFormat::Rgba8Unorm,
        depth: eframe::wgpu::TextureFormat::Depth24Plus,
    }
}

pub(super) fn run_until(harness: &mut Harness<'_, NavesApp>, done: impl Fn(&NavesApp) -> bool) {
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

pub(super) fn camera(h: &Harness<'_, NavesApp>) -> naves_render::Camera {
    h.state().views.active().camera().expect("a camera")
}

pub(super) fn press(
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
fn a_preset_before_the_terrain_is_kept() {
    let root = tempfile::tempdir().unwrap();
    let dir = project(root.path());
    // the 3D view first, and no frame drawn yet: it has no scene to put a preset on
    let mut views = default_views(Some(gpu()));
    views.rotate_left(1);
    let mut app = app(root.path(), &dir).with_views(views);
    assert_eq!(app.views.active().name(), "3D view");
    assert!(
        app.views.active().camera().is_none(),
        "a view that was never drawn has no camera"
    );
    assert!(
        app.views.active_mut().show_preset(ViewPreset::Above),
        "the 3D view takes presets"
    );
    assert!(
        app.views.active().camera().is_none(),
        "the preset waits for the terrain"
    );
    let mut h = state_harness(app);
    run_until(&mut h, |a| a.views.active().camera().is_some());
    h.run_steps(2);
    let camera = camera(&h);
    let pitch = camera.pitch.to_degrees();
    assert!(pitch < -88.0, "it does not look down from above: {pitch}°");
    assert!(
        (pitch + 89.0).abs() < 0.5,
        "it is not the view from above: {pitch}°"
    );
}

#[test]
fn the_north_preset_looks_south() {
    let root = tempfile::tempdir().unwrap();
    let mut h = in_3d(root.path(), false);
    let size = h.state().form.project.map_size_m();
    h.state_mut()
        .views
        .active_mut()
        .show_preset(ViewPreset::North);
    h.run_steps(2);
    let camera = camera(&h);
    let yaw = camera.yaw.rem_euclid(std::f64::consts::TAU);
    assert!(
        (yaw - std::f64::consts::PI).abs() < 1e-6,
        "the north preset looks south, its yaw is {yaw}"
    );
    assert!(camera.pitch < 0.0, "it looks down: {}", camera.pitch);
    assert!(
        camera.eye.y > size / 2.0,
        "the camera stands north of the map: {:?} of {size} m",
        camera.eye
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
    let (at, on) = h
        .state()
        .seen_events
        .iter()
        .find_map(|e| match e {
            ViewEvent::Click { at, on, .. } => Some((*at, on.clone())),
            _ => None,
        })
        .expect("a click was reported");
    assert_eq!((on.at, on.hit), (at, naves_render::Hit::Terrain));
    let ground = h.state().views.active().terrain_height(at).unwrap();
    assert!(
        on.z.is_some_and(|z| (z - ground).abs() < 0.01),
        "{:?} on ground {ground}",
        on.z
    );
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
fn an_orbit_after_a_drag_that_ended_on_the_map_sends_no_release() {
    let root = tempfile::tempdir().unwrap();
    let mut h = in_3d(root.path(), false);
    let at = start_stroke(&mut h, egui::vec2(40.0, 0.0));
    let events = &h.state().seen_events;
    assert!(
        events.iter().any(|e| matches!(e, ViewEvent::Press { .. })),
        "{events:?}"
    );
    // to the map with the button down, where it is let go, and back
    h.key_press_modifiers(egui::Modifiers::CTRL, egui::Key::Tab);
    h.run_steps(3);
    assert_eq!(h.state().views.active().kind(), ViewKind::Map);
    finish_stroke(&mut h, at);
    h.key_press_modifiers(egui::Modifiers::CTRL, egui::Key::Tab);
    h.run_steps(3);
    assert_eq!(h.state().views.active().kind(), ViewKind::ThreeD);
    let before = camera(&h);
    h.state_mut().seen_events.clear();
    drag_by(
        &mut h,
        egui::PointerButton::Primary,
        egui::vec2(80.0, 0.0),
        egui::Modifiers::ALT,
    );
    assert_ne!(camera(&h), before, "it orbits");
    let events = &h.state().seen_events;
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, ViewEvent::Release { .. })),
        "{events:?}"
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

/// The app on a project with roads, in the 3D view, with the edit session ready and the roads placed.
fn in_3d_with_roads(root: &Path) -> Harness<'static, NavesApp> {
    let dir = with_roads(root);
    let mut app = app(root, &dir).with_views(default_views(Some(gpu())));
    super::edit::wait_for_the_session(&mut app);
    let mut h = state_harness(app);
    run_until(&mut h, |a| {
        matches!(a.heightmap, HeightmapState::Ready(_)) && matches!(a.roads, RoadsState::Ready(_))
    });
    h.run_steps(3);
    h.key_press_modifiers(egui::Modifiers::CTRL, egui::Key::Tab);
    h.run_steps(3);
    assert_eq!(h.state().views.active().name(), "3D view");
    h
}

fn shown_height(h: &Harness<'_, NavesApp>, at: WorldPoint) -> f64 {
    h.state()
        .views
        .active()
        .terrain_height(at)
        .expect("the view has a terrain")
}

fn tile_revision(h: &Harness<'_, NavesApp>, tile: (u32, u32)) -> u64 {
    h.state()
        .views
        .active()
        .tile_revision(tile)
        .expect("the view has a terrain")
}

/// The first drag point of the events since the last clear.
fn drag_points(h: &Harness<'_, NavesApp>) -> Vec<WorldPoint> {
    h.state()
        .seen_events
        .iter()
        .filter_map(|e| match e {
            ViewEvent::Drag { at, .. } => Some(*at),
            _ => None,
        })
        .collect()
}

/// Starts a stroke at the centre of the view and drags it by `by` pixels, without letting go.
pub(super) fn start_stroke(h: &mut Harness<'_, NavesApp>, by: egui::Vec2) -> egui::Pos2 {
    let from = h.state().seen_rect.center();
    h.state_mut().seen_events.clear();
    h.hover_at(from);
    h.run_steps(1);
    press(
        h,
        egui::PointerButton::Primary,
        from,
        egui::Modifiers::NONE,
        true,
    );
    h.run_steps(1);
    h.hover_at(from + by);
    h.run_steps(2);
    from + by
}

pub(super) fn finish_stroke(h: &mut Harness<'_, NavesApp>, at: egui::Pos2) {
    press(
        h,
        egui::PointerButton::Primary,
        at,
        egui::Modifiers::NONE,
        false,
    );
    h.run_steps(2);
}

#[test]
fn the_3d_view_shows_the_road_shaped_terrain() {
    let root = tempfile::tempdir().unwrap();
    let h = in_3d_with_roads(root.path());
    let roads = h.state().generated_roads().expect("the roads are there");
    let HeightmapState::Ready(data) = &h.state().heightmap else {
        panic!("the map is ready");
    };
    let size = roads.heightmap.size;
    assert_eq!(size, data.heightmap.size);
    let cell = f64::from(roads.heightmap.cell_m);
    // a vertex the roads moved, away from the edge
    let (col, row, shaped, unshaped) = (1..size - 1)
        .flat_map(|r| (1..size - 1).map(move |c| (c, r)))
        .find_map(|(c, r)| {
            let i = usize::try_from(r * size + c).unwrap();
            let (s, u) = (roads.heightmap.h[i], data.heightmap.h[i]);
            ((s - u).abs() > 0.2).then_some((c, r, s, u))
        })
        .map(|(c, r, s, u)| (c, r, f64::from(s), f64::from(u)))
        .expect("the roads shape the terrain somewhere");
    let at = WorldPoint {
        x: f64::from(col) * cell,
        y: f64::from(row) * cell,
    };
    let seen = shown_height(&h, at);
    assert!(
        (seen - shaped).abs() < 0.01,
        "the view shows {seen} m, the game gets {shaped} m (the unshaped DEM has {unshaped} m)"
    );
}

#[test]
fn a_stroke_previews_while_dragging() {
    let root = tempfile::tempdir().unwrap();
    let dir = project(root.path());
    let mut app = app(root.path(), &dir).with_views(default_views(Some(gpu())));
    super::edit::wait_for_the_session(&mut app);
    let mut h = state_harness(app);
    run_until(&mut h, |a| matches!(a.heightmap, HeightmapState::Ready(_)));
    h.run_steps(3);
    h.key_press_modifiers(egui::Modifiers::CTRL, egui::Key::Tab);
    h.run_steps(3);
    h.key_press(egui::Key::Num1);
    h.run_steps(3);
    h.key_press(egui::Key::B);
    h.run_steps(3);
    let far = (0, 0);
    let far_before = tile_revision(&h, far);
    let end = start_stroke(&mut h, egui::vec2(40.0, 0.0));
    let points = drag_points(&h);
    let at = *points.last().expect("the drag reached the ground");
    // the stroke is not saved yet, but the terrain under it has moved
    let saved = naves_core::edits::TerrainEdits::load(&dir).unwrap();
    assert_eq!(saved.strokes.len(), 0);
    let HeightmapState::Ready(data) = &h.state().heightmap else {
        panic!("the map is ready");
    };
    let unedited = data.heightmap.sample(at.x, at.y).height;
    let seen = shown_height(&h, at);
    assert!(
        (seen - f64::from(unedited)).abs() > 0.1,
        "the view shows {seen} m where the stroke raises the ground from {unedited} m"
    );
    // only the tiles under the brush were made again
    assert_eq!(tile_revision(&h, far), far_before, "a far tile was touched");
    finish_stroke(&mut h, end);
    // the saved stroke shows the same ground, once the map has caught up
    run_until(&mut h, |a| a.map_serial == a.terrain_serial);
    h.run_steps(2);
    assert_eq!(
        naves_core::edits::TerrainEdits::load(&dir)
            .unwrap()
            .strokes
            .len(),
        1
    );
    let after = shown_height(&h, at);
    assert!(
        (after - seen).abs() < 0.01,
        "{after} m after, {seen} m before"
    );
}

#[test]
fn a_brush_stroke_in_3d_stores_the_same_edit_as_in_2d() {
    use crate::gui::testing::FakeViewport;
    let root3 = tempfile::tempdir().unwrap();
    let dir3 = project(root3.path());
    let mut app3 = app(root3.path(), &dir3).with_views(default_views(Some(gpu())));
    super::edit::wait_for_the_session(&mut app3);
    let mut h = state_harness(app3);
    run_until(&mut h, |a| matches!(a.heightmap, HeightmapState::Ready(_)));
    h.run_steps(3);
    h.key_press_modifiers(egui::Modifiers::CTRL, egui::Key::Tab);
    h.run_steps(3);
    h.key_press(egui::Key::Num1);
    h.run_steps(3);
    h.key_press(egui::Key::B);
    h.run_steps(3);
    let end = start_stroke(&mut h, egui::vec2(40.0, 10.0));
    finish_stroke(&mut h, end);
    let events: Vec<ViewEvent> = h
        .state()
        .seen_events
        .iter()
        .filter(|e| {
            matches!(
                e,
                ViewEvent::Press { .. } | ViewEvent::Drag { .. } | ViewEvent::Release { .. }
            )
        })
        .cloned()
        .collect();
    assert!(events.len() >= 3, "{events:?}");
    let in_3d = std::fs::read_to_string(dir3.join("edits/terrain.toml")).unwrap();

    let root2 = tempfile::tempdir().unwrap();
    let dir2 = project(root2.path());
    let mut app2 = app(root2.path(), &dir2);
    super::edit::wait_for_the_session(&mut app2);
    let (fake, handle) = FakeViewport::new();
    let views: Vec<Box<dyn crate::gui::viewport::Viewport>> = vec![Box::new(fake)];
    let mut h2 = state_harness(app2.with_views(views));
    run_until(&mut h2, |a| matches!(a.heightmap, HeightmapState::Ready(_)));
    h2.run_steps(3);
    h2.key_press(egui::Key::Num1);
    h2.run_steps(3);
    h2.key_press(egui::Key::B);
    h2.run_steps(3);
    handle.borrow_mut().queued.extend(events);
    h2.run_steps(3);
    let in_2d = std::fs::read_to_string(dir2.join("edits/terrain.toml")).unwrap();
    assert_eq!(in_3d, in_2d);
}

#[test]
fn an_older_shaped_terrain_does_not_replace_a_newer_preview() {
    use std::sync::Arc;
    let root = tempfile::tempdir().unwrap();
    let dir = project(root.path());
    let mut app = app(root.path(), &dir).with_views(default_views(Some(gpu())));
    super::edit::wait_for_the_session(&mut app);
    let mut h = state_harness(app);
    run_until(&mut h, |a| matches!(a.heightmap, HeightmapState::Ready(_)));
    h.run_steps(3);
    h.key_press_modifiers(egui::Modifiers::CTRL, egui::Key::Tab);
    h.run_steps(3);
    h.key_press(egui::Key::Num1);
    h.run_steps(3);
    h.key_press(egui::Key::B);
    h.run_steps(3);
    let HeightmapState::Ready(data) = &h.state().heightmap else {
        panic!("the map is ready");
    };
    let original = Arc::clone(&data.heightmap);
    let end = start_stroke(&mut h, egui::vec2(40.0, 0.0));
    let at = *drag_points(&h).last().unwrap();
    h.run_steps(3);
    let previewed = shown_height(&h, at);
    assert!((previewed - f64::from(original.sample(at.x, at.y).height)).abs() > 0.1);
    // the roads of the time before the stroke arrive now: they are older than the stroke
    let serial = h.state().terrain_serial;
    h.state_mut().shaped = Some((Arc::clone(&original), serial));
    h.run_steps(3);
    let still = shown_height(&h, at);
    assert!(
        (still - previewed).abs() < 0.001,
        "the older terrain replaced the preview: {still} m, not {previewed} m"
    );
    // and once the stroke is saved and the map caught up, nor does it come back
    finish_stroke(&mut h, end);
    h.state_mut().shaped = Some((Arc::clone(&original), serial));
    run_until(&mut h, |a| a.map_serial == a.terrain_serial);
    h.run_steps(3);
    let later = shown_height(&h, at);
    assert!(
        (later - previewed).abs() < 0.01,
        "{later} m, not {previewed} m"
    );
}

#[test]
fn a_saved_stroke_fits_the_roads_again_in_the_background() {
    let root = tempfile::tempdir().unwrap();
    let mut h = in_3d_with_roads(root.path());
    h.key_press(egui::Key::Num1);
    h.run_steps(3);
    h.key_press(egui::Key::B);
    h.run_steps(3);
    let first = h.state().shaped.as_ref().map(|(_, g)| *g).unwrap();
    let end = start_stroke(&mut h, egui::vec2(40.0, 0.0));
    finish_stroke(&mut h, end);
    // the old roads stay until the new ones are there, then the terrain they shaped is the newer one
    assert!(matches!(h.state().roads, RoadsState::Ready(_)));
    run_until(&mut h, |a| {
        a.shaped
            .as_ref()
            .is_some_and(|(_, g)| *g == a.terrain_serial)
    });
    assert!(h.state().terrain_serial > first);
}

/// A vertex the roads moved, away from the edge: its column, row, shaped and unshaped height.
fn a_cut_vertex(h: &Harness<'_, NavesApp>) -> (WorldPoint, f64, f64) {
    let (shaped_map, _) = h
        .state()
        .shaped
        .clone()
        .expect("the roads shaped the terrain");
    let HeightmapState::Ready(data) = &h.state().heightmap else {
        panic!("the map is ready");
    };
    let size = shaped_map.size;
    let cell = f64::from(shaped_map.cell_m);
    (1..size - 1)
        .flat_map(|r| (1..size - 1).map(move |c| (c, r)))
        .find_map(|(c, r)| {
            let i = usize::try_from(r * size + c).unwrap();
            let (s, u) = (shaped_map.h[i], data.heightmap.h[i]);
            ((s - u).abs() > 0.2).then(|| {
                (
                    WorldPoint {
                        x: f64::from(c) * cell,
                        y: f64::from(r) * cell,
                    },
                    f64::from(s),
                    f64::from(u),
                )
            })
        })
        .expect("the roads shape the terrain somewhere")
}

#[test]
fn the_road_shaping_stays_while_the_roads_are_fitted_again() {
    let root = tempfile::tempdir().unwrap();
    let mut h = in_3d_with_roads(root.path());
    let (at, shaped, unshaped) = a_cut_vertex(&h);
    assert!((shown_height(&h, at) - shaped).abs() < 0.01);
    // the map has caught up with a new edit (the preview job is done), the refit has not arrived
    h.state_mut().terrain_serial += 1;
    h.state_mut().map_serial = h.state().terrain_serial;
    h.run_steps(3);
    let seen = shown_height(&h, at);
    assert!(
        (seen - shaped).abs() < 0.01,
        "the cut jumped: the view shows {seen} m, the roads shaped {shaped} m (the DEM has {unshaped} m)"
    );
}

#[test]
fn a_stroke_stays_on_the_road_shaped_terrain_until_the_refit_arrives() {
    let root = tempfile::tempdir().unwrap();
    let mut h = in_3d_with_roads(root.path());
    h.key_press(egui::Key::Num1);
    h.run_steps(3);
    h.key_press(egui::Key::B);
    h.run_steps(3);
    let (cut, shaped, _) = a_cut_vertex(&h);
    let end = start_stroke(&mut h, egui::vec2(40.0, 0.0));
    let at = *drag_points(&h).last().expect("the drag reached the ground");
    h.run_steps(3);
    let before = shown_height(&h, at);
    finish_stroke(&mut h, end);
    // the preview job is done, the refit is not: the old roads arrive late
    h.state_mut().map_serial = h.state().terrain_serial;
    h.run_steps(3);
    let stroke = shown_height(&h, at);
    assert!(
        (stroke - before).abs() < 0.01,
        "the stroke vanished: {stroke} m, not {before} m"
    );
    let seen = shown_height(&h, cut);
    let far = (cut.x - at.x).hypot(cut.y - at.y) > 100.0;
    assert!(
        !far || (seen - shaped).abs() < 0.01,
        "the cut jumped: {seen} m, not {shaped} m"
    );
}

#[test]
fn the_window_is_repainted_while_the_preview_and_the_refit_run() {
    let root = tempfile::tempdir().unwrap();
    let mut h = in_3d_with_roads(root.path());
    h.key_press(egui::Key::Num1);
    h.run_steps(3);
    h.key_press(egui::Key::B);
    h.run_steps(3);
    let first = h.state().roads_serial;
    let end = start_stroke(&mut h, egui::vec2(40.0, 0.0));
    press(
        &mut h,
        egui::PointerButton::Primary,
        end,
        egui::Modifiers::NONE,
        false,
    );
    // no input from here on: whoever polls the jobs must be woken by the repaint request alone
    let mut seen_job = false;
    let deadline = Instant::now() + crate::gui::testing::HANG_GUARD;
    while h.state().roads_serial == first || h.state().roads_job.is_some() {
        assert!(Instant::now() < deadline, "timed out waiting for the refit");
        h.step();
        let a = h.state();
        if a.preview_job.is_some() || a.roads_job.is_some() || a.source_job.is_some() {
            seen_job = true;
            assert!(a.busy(), "a job runs and no repaint is asked for");
        }
        std::thread::yield_now();
    }
    assert!(seen_job, "no job was seen running");
}

#[test]
fn a_layer_is_made_once_for_the_3d_view_and_again_when_the_map_changes() {
    let root = tempfile::tempdir().unwrap();
    let mut h = in_3d(root.path(), false);
    h.key_press(egui::Key::Num1);
    h.run_steps(3);
    let before = h.state().views.active().renders();
    h.get_by_role_and_label(egui::accesskit::Role::CheckBox, "Too steep to walk")
        .click();
    h.run_steps(4);
    let drawn = h.state().views.active().renders();
    assert_eq!(drawn, before + 1, "one picture for the layer");
    h.run_steps(4);
    assert_eq!(
        h.state().views.active().renders(),
        drawn,
        "the next frames reuse it"
    );
    h.state_mut().views.invalidate_all();
    h.run_steps(4);
    assert!(
        h.state().views.active().renders() >= drawn + 2,
        "the base and the layer are made again"
    );
}

/// Clicks `button` at the centre of the view `times` times.
fn click_centre(h: &mut Harness<'_, NavesApp>, button: egui::PointerButton, times: usize) {
    let pos = h.state().seen_rect.center();
    h.state_mut().seen_events.clear();
    h.hover_at(pos);
    h.run_steps(1);
    for _ in 0..times {
        press(h, button, pos, egui::Modifiers::NONE, true);
        press(h, button, pos, egui::Modifiers::NONE, false);
    }
    h.run_steps(2);
}

#[test]
fn a_right_click_in_3d_reports_the_ground_point() {
    let root = tempfile::tempdir().unwrap();
    let mut h = in_3d(root.path(), false);
    click_centre(&mut h, egui::PointerButton::Secondary, 1);
    assert!(
        h.state()
            .seen_events
            .iter()
            .any(|e| matches!(e, ViewEvent::SecondaryClick { .. })),
        "{:?}",
        h.state().seen_events
    );
}

#[test]
fn a_release_over_the_horizon_ends_the_drag_at_the_last_hit() {
    let root = tempfile::tempdir().unwrap();
    let mut h = in_3d(root.path(), false);
    let rect = h.state().seen_rect;
    let from = rect.center();
    let ground = from + egui::vec2(40.0, 0.0);
    // the camera looks down on the whole map: the top of the view is past its north edge
    let beyond = egui::pos2(from.x, rect.top() + 4.0);
    h.state_mut().seen_events.clear();
    h.hover_at(from);
    h.run_steps(1);
    let none = egui::Modifiers::NONE;
    press(&mut h, egui::PointerButton::Primary, from, none, true);
    h.run_steps(1);
    h.hover_at(ground);
    h.run_steps(2);
    h.hover_at(beyond);
    h.run_steps(2);
    press(&mut h, egui::PointerButton::Primary, beyond, none, false);
    h.run_steps(2);
    let events = &h.state().seen_events;
    let last_drag = events
        .iter()
        .rev()
        .find_map(|e| match e {
            ViewEvent::Drag { at, .. } => Some(*at),
            _ => None,
        })
        .expect("a drag over the ground");
    let releases: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            ViewEvent::Release { at, .. } => Some(*at),
            _ => None,
        })
        .collect();
    assert_eq!(releases, vec![last_drag], "{events:?}");
    let on = events.iter().find_map(|e| match e {
        ViewEvent::Release { on, .. } => Some(on.clone()),
        _ => None,
    });
    let nothing = Pointed {
        at: last_drag,
        z: None,
        hit: naves_render::Hit::None,
        footing: crate::gui::viewport::Footing::Here,
        has_ground: false,
    };
    assert_eq!(on, Some(nothing));
}

/// A box of 4 by 4 by 4 m round `middle`, standing for the placed model 7.
pub(super) fn box_round(middle: naves_render::DVec3) -> naves_render::Instance {
    #[expect(clippy::cast_possible_truncation, reason = "small test coordinates")]
    let [x, y, z] = middle.to_array().map(|v| v as f32);
    naves_render::Instance {
        key: naves_render::ObjectKey::Placed(7),
        matrix: [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [x, y, z, 1.0],
        ],
        bbox_min: [-2.0; 3],
        bbox_max: [2.0; 3],
        kind: naves_render::StandInKind::Prop,
        lift: [0.0; 4],
        model: None,
    }
}

/// Clicks at `pos` and returns the point and what was pointed at.
pub(super) fn click_at(h: &mut Harness<'_, NavesApp>, pos: egui::Pos2) -> (WorldPoint, Pointed) {
    h.state_mut().seen_events.clear();
    h.hover_at(pos);
    h.run_steps(1);
    let none = egui::Modifiers::NONE;
    press(h, egui::PointerButton::Primary, pos, none, true);
    h.run_steps(1);
    press(h, egui::PointerButton::Primary, pos, none, false);
    h.run_steps(2);
    h.state()
        .seen_events
        .iter()
        .find_map(|e| match e {
            ViewEvent::Click { at, on, .. } => Some((*at, on.clone())),
            _ => None,
        })
        .expect("a click was reported")
}

#[test]
fn a_click_on_an_object_reports_it_and_the_ground_behind_it() {
    let root = tempfile::tempdir().unwrap();
    let mut h = in_3d(root.path(), false);
    let pos = h.state().seen_rect.center();
    let (ground, _) = click_at(&mut h, pos);
    let camera = camera(&h);
    // half way between the eye and the ground in the middle of the view
    let height = h.state().views.active().terrain_height(ground).unwrap();
    let target = naves_render::DVec3::new(ground.x, ground.y, height);
    let middle = camera.eye.lerp(target, 0.5);
    h.state_mut()
        .views
        .active_mut()
        .set_objects(vec![box_round(middle)]);
    let (at, on) = click_at(&mut h, pos);
    let placed = naves_render::Hit::Object(naves_render::ObjectKey::Placed(7));
    assert_eq!(on.hit, placed);
    assert!(
        (at.x - ground.x).hypot(at.y - ground.y) < 0.01,
        "the tools keep the ground point: {at:?} {ground:?}"
    );
    assert!(
        on.z.is_some_and(|z| (z - middle.z).abs() <= 2.01),
        "{:?} on the box round {middle}",
        on.z
    );
    assert!((on.at.y - middle.y).abs() <= 2.01, "{:?}", on.at);
    let pointed = h.state().pointed.clone().expect("the app keeps the hover");
    assert_eq!(pointed.hit, placed);
}

#[test]
fn a_box_with_no_ground_behind_it_is_reported_at_its_own_point() {
    let root = tempfile::tempdir().unwrap();
    let mut h = in_3d(root.path(), false);
    let rect = h.state().seen_rect;
    // near the top of the view the ray passes the north edge of the map
    let pos = egui::pos2(rect.center().x, rect.top() + 4.0);
    let camera = camera(&h);
    let ndc = naves_render::DVec2::new(0.0, 1.0 - 8.0 / f64::from(rect.height()));
    let ray = camera.ray(ndc, f64::from(rect.width()) / f64::from(rect.height()));
    let middle = ray.origin + ray.dir * 300.0;
    h.state_mut()
        .views
        .active_mut()
        .set_objects(vec![box_round(middle)]);
    let (at, on) = click_at(&mut h, pos);
    assert!(matches!(on.hit, naves_render::Hit::Object(_)), "{on:?}");
    assert_eq!(at, on.at);
}

#[test]
fn a_box_before_the_near_plane_is_not_under_the_pointer() {
    let root = tempfile::tempdir().unwrap();
    let mut h = in_3d(root.path(), false);
    let rect = h.state().seen_rect;
    let camera = camera(&h);
    // the depth along the view counts, not the way along the ray, which is longer near the corners
    for (x, y) in [(0.0, 0.0), (0.9, -0.9)] {
        let ndc = naves_render::DVec2::new(x, y);
        let ray = camera.ray(ndc, f64::from(rect.width()) / f64::from(rect.height()));
        let per_depth = 1.0 / ray.dir.dot(camera.direction());
        let half = rect.size() / 2.0;
        #[expect(clippy::cast_possible_truncation, reason = "a place on the screen")]
        let pos = rect.center() + egui::vec2(x as f32 * half.x, -y as f32 * half.y);
        for (depth, is_seen) in [(0.3, false), (0.47, false), (0.53, true), (0.7, true)] {
            let mut small = box_round(ray.origin + ray.dir * (depth * per_depth));
            for corner in [&mut small.bbox_min, &mut small.bbox_max] {
                *corner = corner.map(|v| v * 0.002);
            }
            h.state_mut().views.active_mut().set_objects(vec![small]);
            let (_, on) = click_at(&mut h, pos);
            let is_hit = matches!(on.hit, naves_render::Hit::Object(_));
            assert_eq!(is_hit, is_seen, "{depth} m ahead at {x} {y}: {on:?}");
        }
    }
}

/// The 3D view with a box against the sky near the top of the view; returns where on the screen it is.
fn with_a_box_in_the_sky(h: &mut Harness<'_, NavesApp>) -> egui::Pos2 {
    let rect = h.state().seen_rect;
    let pos = egui::pos2(rect.center().x, rect.top() + 4.0);
    let camera = camera(h);
    let ndc = naves_render::DVec2::new(0.0, 1.0 - 8.0 / f64::from(rect.height()));
    let ray = camera.ray(ndc, f64::from(rect.width()) / f64::from(rect.height()));
    h.state_mut()
        .views
        .active_mut()
        .set_objects(vec![box_round(ray.origin + ray.dir * 300.0)]);
    pos
}

#[test]
fn a_click_without_ground_is_for_the_tools_of_objects_only() {
    use crate::gui::levels::Level;
    use crate::gui::shortcuts::ToolId;
    use naves_core::edits::terrain::ShapeKind;

    /// What the ground tools have made or begun: strokes of the terrain and of the ground, shapes, areas, and points.
    fn made(h: &Harness<'_, NavesApp>) -> [usize; 5] {
        let app = h.state();
        let source = &app.edit.session().unwrap().source;
        let (terrain, ground) = (&source.terrain, &source.ground);
        [
            terrain.strokes.len(),
            terrain.shapes.len(),
            ground.strokes.len(),
            ground.areas.len(),
            app.drawing.points.len(),
        ]
    }
    let root = tempfile::tempdir().unwrap();
    let mut h = in_3d_with_roads(root.path());
    let none = egui::Modifiers::NONE;
    let secondary = egui::PointerButton::Secondary;
    for (level, tool, shape) in [
        (Level::Terrain, ToolId::BRUSH, None),
        (Level::Ground, ToolId::BRUSH, None),
        (Level::Ground, ToolId::AREA, None),
        (Level::Roads, ToolId::LINE, None),
        (Level::Terrain, ToolId::AREA, Some(ShapeKind::Pad)),
        (Level::Terrain, ToolId::LINE, Some(ShapeKind::Ditch)),
    ] {
        let app = h.state_mut();
        app.panel.active = level;
        app.item = None;
        app.item_level = None;
        if let Some(shape) = shape {
            app.pick_shape(shape);
        }
        app.tool = tool;
        app.drawing.points.clear();
        h.run_steps(2);
        assert_eq!(h.state().tool, tool, "{level:?}");
        // the panels beside the view differ
        let sky = with_a_box_in_the_sky(&mut h);
        let middle = h.state().seen_rect.center();
        let before = made(&h);
        let (_, on) = click_at(&mut h, sky);
        assert!(matches!(on.hit, naves_render::Hit::Object(_)), "{on:?}");
        assert_eq!(made(&h), before, "{level:?}, {tool:?}, {shape:?}: the sky");
        // over the ground the tool works
        for by in [0.0, 60.0] {
            click_at(&mut h, middle + egui::vec2(by, 0.0));
        }
        let after = made(&h);
        assert_ne!(after, before, "{level:?}, {tool:?}, {shape:?}: the ground");
        // nor does the other button end there what has been begun
        h.hover_at(sky);
        h.run_steps(1);
        press(&mut h, secondary, sky, none, true);
        h.run_steps(1);
        press(&mut h, secondary, sky, none, false);
        h.run_steps(2);
        assert_eq!(made(&h), after, "{level:?}, {tool:?}, {shape:?}: the end");
    }
}

#[test]
fn a_drag_over_a_box_in_the_sky_keeps_to_the_ground() {
    let root = tempfile::tempdir().unwrap();
    let mut h = in_3d(root.path(), false);
    let sky = with_a_box_in_the_sky(&mut h);
    let from = h.state().seen_rect.center();
    let none = egui::Modifiers::NONE;
    h.state_mut().seen_events.clear();
    h.hover_at(from);
    h.run_steps(1);
    press(&mut h, egui::PointerButton::Primary, from, none, true);
    h.run_steps(1);
    h.hover_at(from + egui::vec2(40.0, 0.0));
    h.run_steps(2);
    h.hover_at(sky);
    h.run_steps(2);
    press(&mut h, egui::PointerButton::Primary, sky, none, false);
    h.run_steps(2);
    let events = &h.state().seen_events;
    let drags: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            ViewEvent::Drag { at, on, .. } => Some((*at, on.clone())),
            _ => None,
        })
        .collect();
    assert_ne!(drags.len(), 0);
    for (at, on) in &drags {
        assert_eq!(on.hit, naves_render::Hit::Terrain, "{at:?} {events:?}");
    }
    let last = drags.last().unwrap().0;
    let releases: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            ViewEvent::Release { at, on, .. } => Some((*at, on.hit.clone())),
            _ => None,
        })
        .collect();
    let placed = naves_render::Hit::Object(naves_render::ObjectKey::Placed(7));
    assert_eq!(releases, vec![(last, placed)], "{events:?}");
}

#[test]
fn a_press_on_a_box_in_the_sky_is_not_sent() {
    let root = tempfile::tempdir().unwrap();
    let mut h = in_3d(root.path(), false);
    let sky = with_a_box_in_the_sky(&mut h);
    let ground = h.state().seen_rect.center();
    let none = egui::Modifiers::NONE;
    h.state_mut().seen_events.clear();
    h.hover_at(sky);
    h.run_steps(1);
    press(&mut h, egui::PointerButton::Primary, sky, none, true);
    h.run_steps(1);
    h.hover_at(sky + egui::vec2(20.0, 0.0));
    h.run_steps(2);
    // over the ground too the drag stays unsent, and so does its end
    h.hover_at(ground);
    h.run_steps(2);
    press(&mut h, egui::PointerButton::Primary, ground, none, false);
    h.run_steps(2);
    let of_a_drag = |h: &Harness<'_, NavesApp>| -> Vec<&'static str> {
        let events = h.state().seen_events.iter();
        events
            .filter_map(|e| match e {
                ViewEvent::Press { .. } => Some("press"),
                ViewEvent::Drag { .. } => Some("drag"),
                ViewEvent::Release { .. } => Some("release"),
                _ => None,
            })
            .collect()
    };
    assert_eq!(of_a_drag(&h), Vec::<&str>::new());
    // the next one, from the ground, is sent
    press(&mut h, egui::PointerButton::Primary, ground, none, true);
    h.run_steps(1);
    h.hover_at(ground + egui::vec2(20.0, 0.0));
    h.run_steps(1);
    press(&mut h, egui::PointerButton::Primary, ground, none, false);
    h.run_steps(1);
    let sent = of_a_drag(&h);
    assert_eq!(
        (sent.first(), sent.last()),
        (Some(&"press"), Some(&"release"))
    );
    assert!(sent.contains(&"drag"), "{sent:?}");
}
