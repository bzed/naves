// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The generated trees on the map: a mark each in a close view, the layer switch, the object list without them, and a
//! tree picked, moved and deleted like any generated object. The editor of these tests makes its maps
//! without the vegetation, so they put synthetic trees into the build it holds.

use std::sync::Arc;

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use naves_core::edits::objects::{ObjectAction, ObjectEdits};
use naves_core::objects::{ObjectId, PlacedObject, Tilt};
use naves_core::rocks::ROCK_PRESET;
use naves_core::vegetation::TREE_PRESET;

use super::edit::wait_for_the_session;
use super::*;
use crate::gui::edit::hit::Target;
use crate::gui::edit::overlay::OverlayShape;
use crate::gui::testing::{FakeHandle, FakeViewport};
use crate::gui::trees::TreeIndex;
use crate::gui::viewport::{Pointed, ViewEvent, ViewFocus, Viewport, WorldPoint};
use crate::gui::worker::{HeightmapState, RoadsState};

const MODEL: &str = "dz\\plants_bliss\\tree\\t_example.p3d";

fn at(x: f64, y: f64) -> WorldPoint {
    WorldPoint { x, y }
}

/// A tree of the fill `forest` in the tile `(tx, ty)`.
fn tree(slot: u32, (tx, ty): (i32, i32), x: f64, y: f64) -> PlacedObject {
    PlacedObject {
        id: Some(ObjectId {
            preset: TREE_PRESET.to_string(),
            feature: format!("forest:{tx}:{ty}"),
            slot,
        }),
        model: MODEL.to_string(),
        x,
        y,
        yaw: 0.0,
        scale: 1.0,
    }
}

struct Forest {
    h: Harness<'static, NavesApp>,
    fake: FakeHandle,
    dir: PathBuf,
    /// A place without any road piece around it, where the trees stand.
    clear: (f64, f64),
    _root: tempfile::TempDir,
}

/// The project with its roads built, and five trees in a row at a place of the map that has no piece of road, a sixth
/// far away; the layer of the trees is on.
fn forest() -> Forest {
    let root = tempfile::tempdir().unwrap();
    let dir = with_roads(root.path());
    let mut app = app(root.path(), &dir);
    wait_for_the_session(&mut app);
    let (fake, handle) = FakeViewport::new();
    let views: Vec<Box<dyn Viewport>> = vec![Box::new(fake)];
    let mut h = state_harness(app.with_views(views));
    step_until(&mut h, |h| {
        matches!(h.state().heightmap, HeightmapState::Ready(_))
            && !matches!(h.state().roads, RoadsState::Generating)
    });
    let generated = h.state().generated_roads().expect("the roads are built");
    // a place 60 m from every object of the build
    let size = h.state().form.project.map_size_m();
    let clear = (1..20)
        .flat_map(|i| {
            (1..20).map(move |j| (f64::from(i) * size / 20.0, f64::from(j) * size / 20.0))
        })
        .find(|&(x, y)| {
            generated
                .objects
                .iter()
                .all(|o| (o.x - x).hypot(o.y - y) > 60.0)
        })
        .expect("a place without objects");
    let (x, y) = clear;
    #[expect(clippy::cast_possible_truncation, reason = "small test coordinates")]
    let tile = |v: f64| (v / 256.0).floor() as i32;
    let mut trees: Vec<PlacedObject> = (0..5_i32)
        .map(|i| {
            let x = x + f64::from(i) * 4.0;
            tree(i.unsigned_abs(), (tile(x), tile(y)), x, y)
        })
        .collect();
    trees.push(tree(9, (tile(x + 5000.0), tile(y)), x + 5000.0, y));
    let mut changed = (*generated).clone();
    changed.vegetation = trees;
    let state = h.state_mut();
    state.tree_index = TreeIndex::new(&changed.vegetation);
    state.roads = RoadsState::Ready(Arc::new(changed));
    state.panel.on.insert(MapLayer::Trees);
    h.run_steps(2);
    Forest {
        h,
        fake: handle,
        dir,
        clear,
        _root: root,
    }
}

impl Forest {
    /// Shows the place of the trees with `m_per_px` map metres to a pixel.
    fn look(&mut self, m_per_px: f64) {
        let rect = self.h.state().map_rect;
        let shorter = f64::from(rect.width().min(rect.height()));
        self.fake.borrow_mut().focus = Some(ViewFocus {
            center: at(self.clear.0 + 8.0, self.clear.1),
            span_m: shorter * m_per_px,
        });
        self.h.run_steps(3);
    }

    /// How many marks the overlay of the view has.
    fn marks(&self) -> usize {
        self.h
            .state()
            .overlay_shapes()
            .iter()
            .map(|shape| match shape {
                OverlayShape::Trees { points, .. } => points.len(),
                _ => 0,
            })
            .sum()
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

    fn target(&self) -> Option<Target> {
        self.h.state().selection.as_ref()?.target.clone()
    }

    fn saved(&self) -> ObjectEdits {
        ObjectEdits::load(&self.dir).unwrap()
    }
}

#[test]
fn trees_are_drawn_only_when_zoomed_in() {
    let mut s = forest();
    s.look(1.0);
    assert_eq!(
        s.marks(),
        5,
        "a mark for each tree in view, none for the far one"
    );
    s.look(1.9);
    assert_eq!(s.marks(), 5, "still below 2 m per pixel");
    s.look(2.0);
    assert_eq!(s.marks(), 0, "from 2 m per pixel on there are none");
    s.look(8.0);
    assert_eq!(s.marks(), 0);
}

#[test]
fn only_the_trees_in_view_are_marked() {
    let mut s = forest();
    s.look(0.25);
    // the view is a few hundred metres wide at most: the tree 5 km away is not in it
    let shapes = s.h.state().overlay_shapes();
    let marked: Vec<&Vec<WorldPoint>> = shapes
        .iter()
        .filter_map(|shape| match shape {
            OverlayShape::Trees { points, .. } => Some(points),
            _ => None,
        })
        .collect();
    assert_eq!(marked.len(), 1, "one shape for all the marks");
    assert!(marked[0].iter().all(|p| (p.x - s.clear.0).abs() < 100.0));
}

#[test]
fn the_tree_layer_can_be_switched_off() {
    let mut s = forest();
    s.look(1.0);
    assert_eq!(s.marks(), 5);
    s.h.state_mut().panel.on.remove(&MapLayer::Trees);
    s.h.run_steps(2);
    assert_eq!(s.marks(), 0, "off: no marks");
    // the layer is in the stack, under Objects, and is not a picture of the view
    let def = crate::gui::levels::BUILT
        .iter()
        .find(|d| d.level == crate::gui::levels::Level::Objects)
        .unwrap();
    assert!(def.layers.iter().any(|l| l.layer == MapLayer::Trees));
    s.h.state_mut().panel.on.insert(MapLayer::Trees);
    let drawn: Vec<MapLayer> = s.h.state().drawn_layers().iter().map(|l| l.layer).collect();
    assert!(!drawn.contains(&MapLayer::Trees), "{drawn:?}");
    s.h.run_steps(2);
    assert_eq!(s.marks(), 5);
}

#[test]
fn the_tree_layer_is_kept_in_the_settings() {
    let prefs = naves_core::prefs::MapPrefs {
        start_layers: vec!["trees".to_string()],
        ..Default::default()
    };
    let panel = crate::gui::stack::LayerPanel::from_prefs(&prefs);
    assert!(panel.on.contains(&MapLayer::Trees));
}

#[test]
fn trees_are_not_in_the_object_list() {
    let s = forest();
    let generated = s.h.state().generated_roads().unwrap();
    assert_eq!(generated.vegetation.len(), 6);
    assert!(
        generated
            .objects
            .iter()
            .all(|o| o.id.as_ref().is_none_or(|id| id.preset != TREE_PRESET))
    );
    assert!(
        s.h.state()
            .built_objects()
            .iter()
            .all(|o| o.id.preset != TREE_PRESET),
        "the generated objects of the editor are the pieces"
    );
}

#[test]
fn a_tree_can_be_selected_when_zoomed_in() {
    let mut s = forest();
    s.h.key_press(Key::Num7);
    s.h.run_steps(3);
    s.look(5.0);
    s.click(s.clear.0 + 8.0, s.clear.1);
    assert_eq!(s.target(), None, "zoomed out the trees cannot be picked");
    s.look(0.5);
    s.click(s.clear.0 + 8.0, s.clear.1);
    let Some(Target::Built(id)) = s.target() else {
        panic!("a tree is picked: {:?}", s.h.state().selection);
    };
    assert_eq!(id.preset, TREE_PRESET, "{id}");
    assert_eq!(id.slot, 2);
    assert!(id.to_string().starts_with("veg/"), "{id}");
    // it is outlined and has a handle
    let shapes = s.h.state().built_shapes();
    assert!(
        shapes
            .iter()
            .any(|shape| matches!(shape, OverlayShape::Handle(_)))
    );
}

#[test]
fn x_deletes_a_picked_tree() {
    let mut s = forest();
    s.h.key_press(Key::Num7);
    s.h.run_steps(3);
    s.look(0.5);
    s.click(s.clear.0 + 8.0, s.clear.1);
    s.h.key_press(Key::X);
    s.h.run_steps(3);
    let edits = s.saved().objects;
    assert_eq!(edits.len(), 1, "{edits:?}");
    assert_eq!(edits[0].object.preset, TREE_PRESET);
    assert_eq!(edits[0].edit, ObjectAction::Deleted);
    assert_eq!(edits[0].generated_model, MODEL);
    // one step
    s.h.key_press_modifiers(Modifiers::CTRL, Key::Z);
    s.h.run_steps(3);
    assert_eq!(s.saved().objects.len(), 0);
}

#[test]
fn g_moves_a_picked_tree() {
    let mut s = forest();
    s.h.key_press(Key::Num7);
    s.h.run_steps(3);
    s.look(0.5);
    let (x, y) = (s.clear.0 + 8.0, s.clear.1);
    s.click(x, y);
    s.h.key_press(Key::G);
    s.h.run_steps(3);
    s.send(&[
        ViewEvent::Press {
            at: at(x, y),
            modifiers: Modifiers::NONE,
            on: Pointed::flat(at(x, y)),
        },
        ViewEvent::Drag {
            at: at(x + 6.0, y + 6.0),
            modifiers: Modifiers::NONE,
            on: Pointed::flat(at(x + 6.0, y + 6.0)),
        },
        ViewEvent::Release {
            at: at(x + 6.0, y + 6.0),
            modifiers: Modifiers::NONE,
            on: Pointed::flat(at(x + 6.0, y + 6.0)),
        },
    ]);
    let edits = s.saved().objects;
    assert_eq!(edits.len(), 1, "{edits:?}");
    assert_eq!(edits[0].object.preset, TREE_PRESET);
    let ObjectAction::Moved { at: moved, .. } = edits[0].edit else {
        panic!("not moved: {:?}", edits[0].edit);
    };
    let (mx, my) =
        s.h.state()
            .edit
            .session()
            .unwrap()
            .source
            .frame
            .to_map(moved.0, moved.1)
            .unwrap();
    assert!(
        (mx - (x + 6.0)).hypot(my - (y + 6.0)) < 0.01,
        "moved by (+6, +6): {mx} {my} from {x} {y}"
    );
    // where the build put it, not where it is now
    let (gx, gy) =
        s.h.state()
            .edit
            .session()
            .unwrap()
            .source
            .frame
            .to_map(edits[0].generated_at.0, edits[0].generated_at.1)
            .unwrap();
    assert!((gx - x).hypot(gy - y) < 0.01, "{gx} {gy}");
}

#[test]
fn reset_brings_back_a_tree_taken_away() {
    let mut s = forest();
    s.h.key_press(Key::Num7);
    s.h.run_steps(3);
    s.look(0.5);
    s.click(s.clear.0 + 8.0, s.clear.1);
    s.h.key_press(Key::X);
    s.h.run_steps(3);
    assert_eq!(s.saved().objects.len(), 1);
    s.h.get_by_role_and_label(Role::Button, "Reset")
        .scroll_to_me();
    s.h.run_steps(3);
    s.h.get_by_role_and_label(Role::Button, "Reset").click();
    s.h.run_steps(3);
    assert_eq!(s.saved().objects.len(), 0, "the build plants it again");
    // one step
    s.h.key_press_modifiers(Modifiers::CTRL, Key::Z);
    s.h.run_steps(3);
    assert_eq!(s.saved().objects.len(), 1);
}

#[test]
fn an_id_at_the_edge_of_the_tile_range_finds_nothing_and_does_not_panic() {
    let trees = vec![tree(0, (0, 0), 1.0, 1.0)];
    let index = TreeIndex::new(&trees);
    for (column, row) in [
        (i32::MAX, i32::MIN),
        (i32::MIN, i32::MAX),
        (i32::MAX, i32::MAX),
        (i32::MIN, i32::MIN),
    ] {
        let id = ObjectId {
            preset: TREE_PRESET.to_string(),
            feature: format!("forest:{column}:{row}"),
            slot: 0,
        };
        assert!(index.find(&trees, &id).is_none(), "{id}");
    }
    // an id that names no tile is looked for everywhere
    let id = trees[0].id.clone().unwrap();
    assert!(index.find(&trees, &id).is_some());
}

#[test]
fn the_3d_view_has_no_tree_marks() {
    let mut s = forest();
    s.look(1.0);
    assert_eq!(s.marks(), 5);
    s.fake.borrow_mut().three_d = true;
    s.h.run_steps(2);
    assert_eq!(s.marks(), 0, "the marks are for the map");
}

#[test]
fn a_tree_that_moved_far_is_looked_for_in_the_whole_list_once() {
    // the tree of the tile (0, 0) stands in the tile (9, 9) now: only a walk over the list finds it
    let mut moved = tree(0, (0, 0), 2300.0, 2300.0);
    let gone = tree(1, (0, 0), 1.0, 1.0);
    let trees = vec![tree(2, (0, 0), 5.0, 5.0), moved.clone(), gone.clone()];
    let mut missing = gone.id.clone().unwrap();
    missing.slot = 77;
    let index = TreeIndex::new(&trees);
    let id = moved.id.take().unwrap();
    for _ in 0..50 {
        // the GUI asks for the selected tree on every frame
        assert_eq!(index.find(&trees, &id).map(|t| t.x), Some(2300.0));
        assert!(index.find(&trees, &missing).is_none());
        assert!(index.find(&trees, &gone.id.clone().unwrap()).is_some());
    }
    // the removed (selected, absent) tree and the far one are looked for once each, not once per frame
    assert!(
        index.whole_list_walks() <= 3,
        "{} walks over the whole list",
        index.whole_list_walks()
    );
}

const ROCK: &str = "dz\\rocks\\stone1.p3d";

/// A stone and a big rock beside the trees, 20 and 40 m north of the first; their ids name the 32 m tiles they are in.
fn add_rocks(s: &mut Forest) -> [ObjectId; 2] {
    let (x, y) = s.clear;
    #[expect(clippy::cast_possible_truncation, reason = "small test coordinates")]
    let tile = |v: f64| (v / 32.0).floor() as i32;
    let id = |kind: &str, (x, y): (f64, f64)| ObjectId {
        preset: ROCK_PRESET.to_string(),
        feature: format!("{kind}:{}:{}", tile(x), tile(y)),
        slot: 0,
    };
    let places = [("stone", (x, y + 20.0)), ("big", (x, y + 40.0))];
    let mut changed = (*s.h.state().generated_roads().unwrap()).clone();
    for (kind, at) in places {
        changed.rocks.objects.push(PlacedObject {
            id: Some(id(kind, at)),
            model: ROCK.to_string(),
            x: at.0,
            y: at.1,
            yaw: 0.0,
            scale: 1.0,
        });
        changed.rocks.zeros_m.push(0.0);
        changed.rocks.tilts.push(Tilt::default());
    }
    let state = s.h.state_mut();
    state.rock_index = TreeIndex::rocks(&changed.rocks.objects);
    state.roads = RoadsState::Ready(Arc::new(changed));
    s.h.run_steps(2);
    places.map(|(kind, at)| id(kind, at))
}

#[test]
fn rocks_are_shown_and_picked_like_trees() {
    let mut s = forest();
    let [stone, big] = add_rocks(&mut s);
    s.h.key_press(Key::Num7);
    s.h.run_steps(3);
    s.look(5.0);
    assert_eq!(s.marks(), 0, "zoomed out there are none");
    s.click(s.clear.0, s.clear.1 + 20.0);
    assert_eq!(s.target(), None);
    s.look(0.5);
    assert_eq!(s.marks(), 7, "five trees and two rocks");
    s.click(s.clear.0, s.clear.1 + 40.0);
    assert_eq!(s.target(), Some(Target::Built(big.clone())));
    let origin = s.h.state().selection.as_ref().unwrap().origin.clone();
    assert_eq!(origin.as_deref(), Some("Placed as a big rock."));
    s.click(s.clear.0, s.clear.1 + 20.0);
    assert_eq!(s.target(), Some(Target::Built(stone.clone())));
    let origin = s.h.state().selection.as_ref().unwrap().origin.clone();
    assert_eq!(origin.as_deref(), Some("Placed as a stone."));
    // found by the tile its id names, without a walk over all rocks
    assert!(s.h.state().built_object(&stone).is_some());
    assert_eq!(s.h.state().rock_index.whole_list_walks(), 0);
    assert!(
        s.h.state()
            .built_shapes()
            .iter()
            .any(|shape| matches!(shape, OverlayShape::Handle(_)))
    );
    s.h.key_press(Key::X);
    s.h.run_steps(3);
    let edits = s.saved().objects;
    assert_eq!(edits.len(), 1, "{edits:?}");
    assert_eq!(edits[0].object, stone);
    assert_eq!(edits[0].edit, ObjectAction::Deleted);
    assert_eq!(edits[0].generated_model, ROCK);
    // the outline of what was taken away is shown with the rocks only
    let removed = |s: &Forest| {
        s.h.state()
            .built_shapes()
            .iter()
            .any(|shape| matches!(shape, OverlayShape::Outline { removed: true, .. }))
    };
    assert!(removed(&s));
    s.look(5.0);
    assert!(!removed(&s));
}
