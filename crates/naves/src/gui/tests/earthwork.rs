// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Earthwork shapes in a section of their own on every level but the project, drawn with Area and Line, saved to `edits/terrain.toml`.

use egui::{Key, Modifiers};
use naves_core::edits::{Height, ShapeKind, Stage, TerrainEdits};

use super::edit::wait_for_the_session;
use super::*;
use crate::gui::levels::Level;
use crate::gui::shortcuts::ToolId;
use crate::gui::testing::{FakeHandle, FakeViewport};
use crate::gui::viewport::{Pointed, ViewEvent, ViewFocus, Viewport, WorldPoint};
use crate::gui::worker::HeightmapState;

const NAMES: [&str; 9] = [
    "Pad",
    "Cut to a height",
    "Fill to a height",
    "Mound",
    "Pit",
    "Ramp",
    "Ditch",
    "Embankment",
    "Terrace step",
];

fn at(x: f64, y: f64) -> WorldPoint {
    WorldPoint { x, y }
}

struct Setup {
    h: Harness<'static, NavesApp>,
    fake: FakeHandle,
    dir: PathBuf,
    _root: tempfile::TempDir,
}

fn setup() -> Setup {
    let root = tempfile::tempdir().unwrap();
    let dir = with_roads(root.path());
    let mut app = app(root.path(), &dir);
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
    Setup {
        h,
        fake: handle,
        dir,
        _root: root,
    }
}

impl Setup {
    fn level(&mut self, key: Key) {
        self.h.key_press(key);
        self.h.run_steps(3);
    }

    fn key(&mut self, key: Key) {
        self.h.key_press(key);
        self.h.run_steps(3);
    }

    fn key_with(&mut self, modifiers: Modifiers, key: Key) {
        self.h.key_press_modifiers(modifiers, key);
        self.h.run_steps(3);
    }

    /// Opens the section of the shapes (it starts folded) and clicks the shape.
    ///
    /// Background work (problems, previews) may still change the panel above the section between the scroll and
    /// the click, so a click that missed the header is made again.
    fn open_shapes(&mut self) {
        let deadline = std::time::Instant::now() + crate::gui::testing::HANG_GUARD;
        while self.h.query_by_label("Pad").is_none() {
            assert!(
                std::time::Instant::now() < deadline,
                "the shapes section does not open"
            );
            self.h.get_by_label("Earthwork shapes").scroll_to_me();
            self.h.run_steps(3);
            self.h.get_by_label("Earthwork shapes").click();
            self.h.run_steps(3);
        }
    }

    fn pick(&mut self, name: &str) {
        // the section is under the level's panel, below a long list on the Roads level
        self.open_shapes();
        self.h.get_by_label(name).scroll_to_me();
        self.h.run_steps(3);
        self.h.get_by_label(name).click();
        self.h.run_steps(3);
    }

    fn send(&mut self, events: &[ViewEvent]) {
        self.fake.borrow_mut().queued.extend_from_slice(events);
        self.h.run_steps(3);
    }

    fn click(&mut self, x: f64, y: f64) {
        self.send(&[ViewEvent::Click {
            at: at(x, y),
            modifiers: Modifiers::NONE,
            on: Pointed::flat(at(x, y)),
        }]);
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

    fn saved(&self) -> TerrainEdits {
        TerrainEdits::load(&self.dir).unwrap()
    }

    fn frame(&self) -> naves_core::heightmap::MapGeo {
        self.h.state().edit.session().unwrap().source.frame.clone()
    }
}

#[test]
fn every_level_but_the_project_has_the_earthwork_shapes() {
    let mut s = setup();
    for key in [Key::Num1, Key::Num2, Key::Num4] {
        s.level(key);
        s.open_shapes();
        let rows: Vec<Option<f32>> = NAMES
            .iter()
            .map(|n| s.h.query_by_label(n).map(|node| node.rect().min.y))
            .collect();
        assert!(rows.iter().all(Option::is_some), "{key:?}: {rows:?}");
        let ys: Vec<f32> = rows.into_iter().flatten().collect();
        assert!(ys.windows(2).all(|w| w[0] < w[1]), "{key:?}: {ys:?}");
    }
    // nothing is placed on the project
    s.level(Key::Num0);
    assert!(s.h.query_by_label("Earthwork shapes").is_none());
    assert!(s.h.query_by_label("Pad").is_none());
}

#[test]
fn picking_a_pad_switches_to_area() {
    let mut s = setup();
    s.level(Key::Num1);
    s.pick("Pad");
    assert_eq!(s.h.state().tool, ToolId::AREA);
    assert_eq!(s.h.state().item.as_deref(), Some("earthwork.pad"));
}

#[test]
fn picking_a_ditch_switches_to_line() {
    let mut s = setup();
    s.level(Key::Num2);
    s.pick("Ditch");
    assert_eq!(s.h.state().tool, ToolId::LINE);
}

#[test]
fn on_roads_a_line_shape_draws_a_shape_not_a_road() {
    let mut s = setup();
    s.level(Key::Num4);
    s.pick("Ditch");
    s.click(520.0, 540.0);
    s.click(560.0, 560.0);
    s.key(Key::Space);
    let saved = s.saved();
    assert_eq!(saved.shapes.len(), 1);
    let ditch = &saved.shapes[0];
    assert_eq!(ditch.kind, ShapeKind::Ditch);
    assert_eq!(ditch.line.len(), 2);
    assert_eq!(ditch.width_m, Some(2.0));
    assert_eq!(ditch.height_m, Some(1.0));
    assert_eq!(ditch.blend_m, 10.0);
    assert_eq!(ditch.stage, Stage::Ground);
    assert!(!s.dir.join("edits/ways.toml").exists());
}

#[test]
fn four_clicks_and_space_make_a_pad() {
    let mut s = setup();
    s.level(Key::Num1);
    s.pick("Pad");
    let corners = [
        (700.0, 700.0),
        (800.0, 700.0),
        (800.0, 800.0),
        (700.0, 800.0),
    ];
    for (x, y) in corners {
        s.click(x, y);
    }
    s.key(Key::Space);
    let saved = s.saved();
    assert_eq!(saved.shapes.len(), 1);
    let pad = &saved.shapes[0];
    assert_eq!(pad.kind, ShapeKind::Pad);
    assert_eq!(pad.target, Some(Height::Offset(0.0)));
    assert_eq!(pad.ring.len(), 4);
    let frame = s.frame();
    for (&(lat, lon), (x, y)) in pad.ring.iter().zip(corners) {
        let (px, py) = frame.to_map(lat, lon).unwrap();
        assert!((px - x).hypot(py - y) < 0.01, "{px} {py}");
    }
    assert_eq!(s.h.state().drawing.points.len(), 0);
}

#[test]
fn a_drag_makes_a_rectangle() {
    let mut s = setup();
    s.level(Key::Num1);
    s.pick("Pad");
    s.drag((600.0, 600.0), (640.0, 630.0), Modifiers::NONE);
    let saved = s.saved();
    assert_eq!(saved.shapes.len(), 1);
    let frame = s.frame();
    let mut xs = Vec::new();
    let mut ys = Vec::new();
    for &(lat, lon) in &saved.shapes[0].ring {
        let (x, y) = frame.to_map(lat, lon).unwrap();
        xs.push(x);
        ys.push(y);
    }
    assert_eq!(xs.len(), 4);
    let min = |v: &[f64]| v.iter().copied().fold(f64::MAX, f64::min);
    let max = |v: &[f64]| v.iter().copied().fold(f64::MIN, f64::max);
    assert!((min(&xs) - 600.0).abs() < 0.01 && (max(&xs) - 640.0).abs() < 0.01);
    assert!((min(&ys) - 600.0).abs() < 0.01 && (max(&ys) - 630.0).abs() < 0.01);
}

#[test]
fn alt_drag_makes_a_circle() {
    let mut s = setup();
    s.level(Key::Num1);
    s.pick("Mound");
    s.drag((600.0, 600.0), (630.0, 600.0), Modifiers::ALT);
    let saved = s.saved();
    let ring = &saved.shapes[0].ring;
    assert_eq!(ring.len(), 32);
    let frame = s.frame();
    for &(lat, lon) in ring {
        let (x, y) = frame.to_map(lat, lon).unwrap();
        let r = (x - 600.0).hypot(y - 600.0);
        assert!((r - 30.0).abs() < 0.3, "{r}");
    }
}

#[test]
fn two_points_are_not_an_area() {
    let mut s = setup();
    s.level(Key::Num1);
    s.pick("Pad");
    s.click(700.0, 700.0);
    s.click(760.0, 700.0);
    s.key(Key::Space);
    assert!(!s.dir.join("edits/terrain.toml").exists());
    assert!(s.h.query_by_label("Click at least three points.").is_some());
    assert_eq!(s.h.state().drawing.points.len(), 2);
}

#[test]
fn shift_v_picks_the_last_shape_again() {
    let mut s = setup();
    s.level(Key::Num2);
    s.key_with(Modifiers::SHIFT, Key::V);
    assert!(s.h.query_by_label("No shape used yet.").is_some());
    assert_eq!(s.h.state().item, None);
    s.pick("Ditch");
    s.level(Key::Num4);
    assert_eq!(s.h.state().item, None);
    s.key_with(Modifiers::SHIFT, Key::V);
    assert_eq!(s.h.state().item.as_deref(), Some("earthwork.ditch"));
    assert_eq!(s.h.state().tool, ToolId::LINE);
}

/// V with nothing picked picks the last area shape, or a pad the first time; C the last line shape, or a ditch.
/// On the Ground level V is that level's own Area tool and picks no shape.
#[test]
fn v_and_c_pick_a_shape_when_none_is_picked() {
    let mut s = setup();
    s.level(Key::Num1);
    s.key(Key::V);
    assert_eq!(s.h.state().item.as_deref(), Some("earthwork.pad"));
    assert_eq!(s.h.state().tool, ToolId::AREA);
    // the mound is drawn, and V brings it back on another level
    s.pick("Mound");
    s.drag((600.0, 600.0), (640.0, 640.0), Modifiers::NONE);
    s.level(Key::Num2);
    assert_eq!(s.h.state().item, None, "a level change picks nothing");
    s.key(Key::V);
    assert_eq!(
        s.h.state().item,
        None,
        "the Ground level's V is its own Area tool"
    );
    assert_eq!(s.h.state().tool, ToolId::AREA);
    // a level without an Area of its own draws the mound again
    s.level(Key::Num4);
    s.key(Key::V);
    assert_eq!(s.h.state().item.as_deref(), Some("earthwork.mound"));
    assert_eq!(s.h.state().tool, ToolId::AREA);
}

/// C picks the ditch on the levels that have no Line of their own; on Roads it stays the level's Draw.
#[test]
fn c_picks_the_ditch_where_the_level_has_no_line() {
    let mut s = setup();
    for key in [Key::Num1, Key::Num2, Key::Num0] {
        s.level(key);
        s.key(Key::C);
        assert_eq!(
            s.h.state().item.as_deref(),
            Some("earthwork.ditch"),
            "{key:?}"
        );
        assert_eq!(s.h.state().tool, ToolId::LINE, "{key:?}");
    }
    s.level(Key::Num4);
    s.key(Key::C);
    assert_eq!(s.h.state().item, None, "Roads draws roads with Line");
    assert_eq!(s.h.state().tool, ToolId::LINE);
}

#[test]
fn shift_r_picks_the_ramp() {
    let mut s = setup();
    s.level(Key::Num1);
    s.key_with(Modifiers::SHIFT, Key::R);
    assert_eq!(s.h.state().item.as_deref(), Some("earthwork.ramp"));
    assert_eq!(s.h.state().tool, ToolId::LINE);
    assert_eq!(s.h.state().panel.active, Level::Terrain);
}

#[test]
fn the_earthwork_shapes_come_after_the_level_panel() {
    let mut s = setup();
    s.level(Key::Num1);
    let y = |label: &str| s.h.get_by_label(label).rect().min.y;
    assert!(y("Map size") < y("Earthwork shapes"));
}

#[test]
fn a_ramp_gets_its_defaults() {
    let mut s = setup();
    s.level(Key::Num1);
    s.pick("Ramp");
    s.click(600.0, 600.0);
    s.click(650.0, 600.0);
    s.key(Key::Enter);
    let ramp = &s.saved().shapes[0];
    assert_eq!(ramp.kind, ShapeKind::Ramp);
    assert_eq!(ramp.from, Some(Height::Offset(0.0)));
    assert_eq!(ramp.to, Some(Height::Offset(3.0)));
    assert_eq!(ramp.width_m, Some(6.0));
}
