// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the build made: a generated piece is picked, moved, deleted and replaced on the Objects level, and a
//! bridge span is picked with Alt on the Roads level and replaced, scaled, offset, given earthwork and reset.

use std::collections::BTreeSet;
use std::sync::Arc;

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use naves_core::edits::objects::{
    BridgeReplacement, NewObjectEdit, ObjectAction, ObjectEdit, ObjectEdits,
};
use naves_core::edits::{By, Earthwork, ElementId};
use naves_core::objects::{GeneratedObject, ObjectId, PlacedObject};
use naves_core::render::MapLayer;
use naves_core::vegetation::TREE_PRESET;
use naves_export::generate::BuiltSpan;
use naves_export::model_catalog::{Category, ModelCatalog};
use naves_export::plant_library::LIBRARY;

use super::edit::wait_for_the_session;
use super::*;
use crate::gui::edit::built::{
    BuiltChange, SPAN_STATUS, SpanChange, built_properties, span_properties,
};
use crate::gui::edit::hit::Target;
use crate::gui::edit::overlay::OverlayShape;
use crate::gui::levels::{Level, roads};
use crate::gui::palette::{ItemKind, ItemSource, Thumbnail};
use crate::gui::selection::Selection;
use crate::gui::shortcuts::ToolId;
use crate::gui::testing::{FakeHandle, FakeViewport};
use crate::gui::trees::TreeIndex;
use naves_render::{Hit, ObjectKey};

use crate::gui::viewport::{Pointed, ViewEvent, ViewFocus, Viewport, WorldPoint};
use crate::gui::worker::{HeightmapState, ModelsError, RoadsState};

fn at(x: f64, y: f64) -> WorldPoint {
    WorldPoint { x, y }
}

/// A bridge model of the catalogue, as the list offers it.
struct Model {
    /// Its name in the list.
    name: String,
    /// Its path, as the file stores it.
    path: String,
}

fn bridge_model(h: &Harness<'_, NavesApp>) -> Model {
    let item = roads::items(h.state())
        .into_iter()
        .find(|i| i.group == "Bridges" && i.kind == ItemKind::Model)
        .expect("the catalogue of the fake tools has bridges");
    Model {
        path: item
            .id
            .strip_prefix("model.")
            .expect("a model item")
            .to_string(),
        name: item.name,
    }
}

/// The catalogue of the game's models must be read before a model can be listed or drawn.
pub(super) fn wait_for_the_catalog(app: &mut NavesApp) {
    let deadline = Instant::now() + crate::gui::testing::HANG_GUARD;
    while app.catalog_job.is_some() {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for the catalog"
        );
        app.poll_background();
        std::thread::yield_now();
    }
    assert!(app.catalog.is_some(), "the models of the fake tools");
}

pub(super) struct Setup {
    pub(super) h: Harness<'static, NavesApp>,
    fake: FakeHandle,
    pub(super) dir: PathBuf,
    _root: tempfile::TempDir,
}

/// The roads of the project that could be made a bridge: of at least three nodes, each once, the shortest first.
fn bridge_candidates(app: &NavesApp) -> Vec<naves_core::osm::OsmWay> {
    let session = app.edit.session().expect("the source is read");
    let mut ways: Vec<_> = session
        .projected()
        .iter()
        .filter_map(|way| session.original(way.id))
        .filter(|way| way.nodes.len() >= 3)
        .filter(|way| {
            matches!(
                naves_core::features::classify(&way.tags),
                Some(naves_core::features::FeatureKind::Road { .. })
            )
        })
        .filter(|way| !way.tags.contains_key("bridge"))
        .cloned()
        .collect();
    ways.sort_by(|a, b| {
        let length = |way: &naves_core::osm::OsmWay| {
            way.points
                .windows(2)
                .map(|w| (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1))
                .sum::<f64>()
        };
        length(a).total_cmp(&length(b))
    });
    ways
}

/// The project with one of its roads made a bridge and a road crossing under the middle of it, so that the build
/// lays a span: a bridge over a road is a panel grid. The roads are placed again with them.
fn make_a_bridge(app: &mut NavesApp) {
    let original = bridge_candidates(app)
        .into_iter()
        .next()
        .expect("a road with three nodes");
    app.edit_way(|edits, source| {
        let mut tags = original.tags.clone();
        tags.insert("bridge".to_string(), "yes".to_string());
        tags.insert("layer".to_string(), "1".to_string());
        let nodes: Vec<ElementId> = original
            .nodes
            .iter()
            .filter_map(|&node| ElementId::from_raw(node))
            .collect();
        edits.modify_way(&original, tags, nodes, By::User)?;
        // the road below crosses the bridge at its middle, square across its line
        let frame = &source.frame;
        let line: Vec<(f64, f64)> = original
            .points
            .iter()
            .filter_map(|&(lat, lon)| frame.to_map(lat, lon).ok())
            .collect();
        let half = line.len() / 2;
        let at = line.get(half).copied();
        let before = line.get(half.wrapping_sub(1)).copied();
        let after = line.get(half + 1).copied();
        let (Some(at), Some(before), Some(after)) = (at, before, after) else {
            return Ok(());
        };
        let (dx, dy) = (after.0 - before.0, after.1 - before.1);
        let length = dx.hypot(dy);
        let across = (-dy / length, dx / length);
        let below = [
            (at.0 - 40.0 * across.0, at.1 - 40.0 * across.1),
            (at.0 + 40.0 * across.0, at.1 + 40.0 * across.1),
        ];
        let mut tags = std::collections::BTreeMap::new();
        tags.insert("highway".to_string(), "track".to_string());
        let index = naves_core::edits::NodeIndex::new(&source.ways, frame);
        edits.add_line(&index, frame, tags, &below, By::User)?;
        // and a stream under the same crossing: water keeps a bridge whatever its height (a bridge with nothing
        // underneath it is plain road, see `naves_core::bridgekind::LEVEL_MAX_M`), and the build needs a span here
        let mut water = std::collections::BTreeMap::new();
        water.insert("waterway".to_string(), "stream".to_string());
        let ends: Vec<(f64, f64)> = below
            .iter()
            .filter_map(|&(x, y)| frame.to_geo(x, y).ok())
            .collect();
        let mut nodes = Vec::new();
        for (lat, lon) in ends {
            nodes.push(edits.new_node(lat, lon, By::User)?);
        }
        edits.add_way(water, nodes, By::User)?;
        Ok(())
    })
    .expect("the bridge is one edit");
    app.reload_roads();
    wait_for_the_roads(app);
    assert!(
        app.generated_roads()
            .is_some_and(|generated| !generated.spans.is_empty()),
        "the bridge way is a span"
    );
}

fn setup_with(bridge: bool) -> Setup {
    setup_at(bridge, 1.0)
}

/// The same for a project whose map is `horizontal` map metres per real metre.
fn setup_at(bridge: bool, horizontal: f64) -> Setup {
    setup_of(bridge, horizontal, |app| app)
}

/// The same with `change` applied to the app before the window.
pub(super) fn setup_of(
    bridge: bool,
    horizontal: f64,
    change: impl FnOnce(NavesApp) -> NavesApp,
) -> Setup {
    let root = tempfile::tempdir().unwrap();
    let dir = with_roads_at(root.path(), horizontal);
    let mut app = app(root.path(), &dir);
    wait_for_the_session(&mut app);
    wait_for_the_catalog(&mut app);
    if bridge {
        make_a_bridge(&mut app);
    }
    let mut app = change(app);
    super::models::wait_for_the_models(&mut app);
    let (fake, handle) = FakeViewport::new();
    let views: Vec<Box<dyn Viewport>> = vec![Box::new(fake)];
    let mut h = state_harness(app.with_views(views));
    // The heightmap and the roads are read in separate background jobs, and every test here looks at what the roads
    // build made: without that build there is no generated object at all, so the setup waits for both.
    step_until(&mut h, |h| {
        matches!(h.state().heightmap, HeightmapState::Ready(_))
            && !matches!(h.state().roads, RoadsState::Generating)
    });
    assert!(
        matches!(h.state().roads, RoadsState::Ready(_)),
        "the roads are built"
    );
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

/// The project as the other tasks leave it: the roads built, and a model of the catalogue read.
fn setup() -> Setup {
    setup_with(false)
}

/// The model of the house of the fake game install.
const HOUSE: &str = r"dz\structures\residential\house.p3d";

/// The object of one part of a building: `building/way/<number>/<slot>`, slot 0 being the whole building.
fn building_part(way: i64, slot: u32) -> ObjectId {
    format!("building/way/{way}/{slot}")
        .parse()
        .expect("a well-formed object id")
}

/// A building of the last build, standing at `(x, y)` with no turn.
fn a_building(id: ObjectId, model: &str, x: f64, y: f64) -> PlacedObject {
    PlacedObject {
        id: Some(id),
        model: model.to_string(),
        x,
        y,
        yaw: 0.0,
        scale: 1.0,
    }
}

/// How many outlines of the last build the shapes hold at one of `places`: `selected` says whether the selected ones
/// are counted, the others when it is none.
fn outlines_at(s: &Setup, places: &[(f64, f64)], selected: Option<bool>, removed: bool) -> usize {
    s.h.state()
        .built_shapes()
        .into_iter()
        .filter_map(|shape| match shape {
            OverlayShape::Outline {
                at,
                selected: is_selected,
                removed: is_removed,
                ..
            } => Some((at, is_selected, is_removed)),
            _ => None,
        })
        .filter(|(at, is_selected, is_removed)| {
            selected.is_none_or(|want| *is_selected == want)
                && *is_removed == removed
                && places.iter().any(|(x, y)| (at.x - x).hypot(at.y - y) < 1.0)
        })
        .count()
}

/// The same, with a bridge in it: the span tests need one.
fn setup_with_a_bridge() -> Setup {
    setup_with(true)
}

impl Setup {
    pub(super) fn level(&mut self, key: Key) {
        self.h.key_press(key);
        self.h.run_steps(3);
    }

    fn key(&mut self, key: Key) {
        self.h.key_press(key);
        self.h.run_steps(3);
    }

    pub(super) fn key_with(&mut self, modifiers: Modifiers, key: Key) {
        self.h.key_press_modifiers(modifiers, key);
        self.h.run_steps(3);
    }

    /// Picks `name` in the list.
    fn pick(&mut self, name: &str) {
        // hundreds of models: narrow the list so that the row is in view
        self.h.state_mut().palette.search = name.to_string();
        self.h.run_steps(2);
        self.h.get_by_label(name).click();
        self.h.run_steps(3);
        self.h.state_mut().palette.search.clear();
        self.h.run_steps(2);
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

    fn alt_click(&mut self, x: f64, y: f64) {
        self.send(&[ViewEvent::Click {
            at: at(x, y),
            modifiers: Modifiers::ALT,
            on: Pointed::flat(at(x, y)),
        }]);
    }

    fn drag(&mut self, from: (f64, f64), to: (f64, f64)) {
        self.send(&[
            ViewEvent::Press {
                at: at(from.0, from.1),
                modifiers: Modifiers::NONE,
                on: Pointed::flat(at(from.0, from.1)),
            },
            ViewEvent::Drag {
                at: at(to.0, to.1),
                modifiers: Modifiers::NONE,
                on: Pointed::flat(at(to.0, to.1)),
            },
            ViewEvent::Release {
                at: at(to.0, to.1),
                modifiers: Modifiers::NONE,
                on: Pointed::flat(at(to.0, to.1)),
            },
        ]);
    }

    pub(super) fn saved(&self) -> ObjectEdits {
        ObjectEdits::load(&self.dir).unwrap()
    }

    fn frame(&self) -> naves_core::heightmap::MapGeo {
        self.h.state().edit.session().unwrap().source.frame.clone()
    }

    fn target(&self) -> Option<Target> {
        self.h.state().selection.as_ref()?.target.clone()
    }

    /// The map metres of a `(lat, lon)`.
    fn position(&self, at: (f64, f64)) -> (f64, f64) {
        self.frame().to_map(at.0, at.1).unwrap()
    }

    /// Where the view of the test shows the map.
    pub(super) fn focus(&self) -> Option<ViewFocus> {
        self.fake.borrow().focus
    }

    /// The last build of the roads with `objects` among what it placed, out of sight of the roads: the map of these
    /// tests has no building, so a test gives the generation the ones it needs.
    fn with_built_objects(&mut self, objects: Vec<PlacedObject>) {
        let app = self.h.state_mut();
        let mut changed = (*app.generated_roads().expect("the roads are built")).clone();
        changed.objects.extend(objects);
        app.roads = RoadsState::Ready(Arc::new(changed));
        self.h.run_steps(3);
    }
}

/// A generated object of the last build that is no bridge part: a road piece or a junction.
fn piece(h: &Harness<'_, NavesApp>) -> GeneratedObject {
    let generated = h.state().generated_roads().expect("the roads are built");
    let in_span: BTreeSet<&ObjectId> = generated
        .spans
        .iter()
        .flat_map(|span| span.objects.iter())
        .collect();
    h.state()
        .built_objects()
        .into_iter()
        .find(|object| !in_span.contains(&object.id))
        .expect("the build placed pieces")
}

/// A bridge span of the last build.
fn span(h: &Harness<'_, NavesApp>) -> BuiltSpan {
    h.state()
        .generated_roads()
        .expect("the roads are built")
        .spans
        .first()
        .cloned()
        .expect("the build laid a bridge")
}

/// How far the catalogue's outline of `model` reaches along its length, in map metres: half of it.
fn half_length(h: &Harness<'_, NavesApp>, model: &str) -> f64 {
    let outline = h
        .state()
        .catalog
        .as_deref()
        .expect("the catalogue of the fake tools")
        .footprint(model)
        .expect("the catalogue knows the model");
    outline
        .iter()
        .map(|&(x, _)| x.abs())
        .fold(0.0_f64, f64::max)
}

/// The piece of the last build with the longest outline: a footprint drawn at half its size is off by its whole other
/// half, not by a rounding.
fn longest_piece(h: &Harness<'_, NavesApp>) -> GeneratedObject {
    h.state()
        .built_objects()
        .into_iter()
        .max_by(|a, b| half_length(h, &a.model).total_cmp(&half_length(h, &b.model)))
        .expect("the build placed pieces")
}

/// A piece of the last build that a point three quarters of the way along it is nearest to: a click or a press there
/// is on no other piece, so that what it picks or moves is this one.
fn piece_with_a_clear_far_end(h: &Harness<'_, NavesApp>) -> GeneratedObject {
    let objects = h.state().built_objects();
    objects
        .iter()
        .find(|piece| {
            let (along, across) = far_end(h, piece);
            let at = (piece.x + along, piece.y + across);
            objects
                .iter()
                .min_by(|a, b| {
                    (at.0 - a.x)
                        .hypot(at.1 - a.y)
                        .total_cmp(&(at.0 - b.x).hypot(at.1 - b.y))
                })
                .is_some_and(|nearest| nearest.id == piece.id)
        })
        .cloned()
        .expect("a piece whose far end is clear")
}

/// How far three quarters of the way along `piece` is from its origin, as east and north in map metres.
fn far_end(h: &Harness<'_, NavesApp>, piece: &GeneratedObject) -> (f64, f64) {
    let (sin, cos) = piece.yaw.sin_cos();
    let along = 0.75 * half_length(h, &piece.model);
    (along * sin, along * cos)
}

/// The setup with a bridge of the last build picked on the Roads level and replaced by a bridge model.
pub(super) fn replaced_span() -> (Setup, BuiltSpan) {
    let mut s = setup_with_a_bridge();
    let span = span(&s.h);
    let model = bridge_model(&s.h);
    s.level(Key::Num4);
    s.alt_click(span.at.0, span.at.1);
    assert_eq!(
        s.target(),
        Some(Target::Span(span.id.clone())),
        "the span is picked"
    );
    s.pick(&model.name);
    assert_eq!(s.saved().bridges.len(), 1, "the bridge model replaced it");
    (s, span)
}

#[test]
fn a_click_on_objects_picks_a_built_piece() {
    let mut s = setup();
    let piece = piece(&s.h);
    s.level(Key::Num7);
    s.click(piece.x, piece.y);
    let picked =
        s.h.state()
            .selection
            .clone()
            .expect("the piece under the click is picked");
    assert_eq!(picked.level, Level::Objects);
    assert_eq!(picked.target, Some(Target::Built(piece.id.clone())));
    assert!(
        picked
            .origin
            .as_ref()
            .is_some_and(|o| o.contains(&piece.id.feature)),
        "the properties say which stretch built it: {:?}",
        picked.origin
    );
}

#[test]
fn g_moves_a_built_piece() {
    let mut s = setup();
    let piece = piece(&s.h);
    s.level(Key::Num7);
    s.click(piece.x, piece.y);
    s.key(Key::G);
    assert_eq!(s.h.state().tool, ToolId::MOVE);
    s.drag((piece.x, piece.y), (piece.x + 10.0, piece.y + 20.0));
    let edits = s.saved().objects;
    assert_eq!(edits.len(), 1, "{edits:?}");
    let edit = &edits[0];
    assert_eq!(edit.object, piece.id);
    assert_eq!(edit.generated_model, piece.model);
    let ObjectAction::Moved { at, .. } = edit.edit else {
        panic!("not moved: {:?}", edit.edit);
    };
    let (x, y) = s.position(at);
    assert!(
        (x - (piece.x + 10.0)).hypot(y - (piece.y + 20.0)) < 0.01,
        "{x} {y}"
    );
    // where the build put it, not where it is now
    let (gx, gy) = s.position(edit.generated_at);
    assert!((gx - piece.x).hypot(gy - piece.y) < 0.01, "{gx} {gy}");
    // one gesture, one step
    s.key_with(Modifiers::CTRL, Key::Z);
    assert_eq!(s.saved().objects.len(), 0, "the edit is gone");
}

#[test]
fn a_replaced_piece_is_not_moved() {
    let mut s = setup();
    let piece = piece(&s.h);
    let model = bridge_model(&s.h);
    s.level(Key::Num7);
    s.click(piece.x, piece.y);
    s.pick(&model.name);
    s.h.get_by_role_and_label(Role::Button, "Replace with the picked model")
        .click();
    s.h.run_steps(3);
    let before = s.saved().objects;
    assert!(matches!(before[0].edit, ObjectAction::Replaced { .. }));
    s.key(Key::G);
    s.drag((piece.x, piece.y), (piece.x + 10.0, piece.y + 20.0));
    assert_eq!(s.saved().objects, before, "the replacement stays");
    assert!(
        s.h.query_by_label_contains("is replaced by another model")
            .is_some(),
        "the status line says why"
    );
    // without the replacement it goes on
    s.key_with(Modifiers::CTRL, Key::Z);
    s.drag((piece.x, piece.y), (piece.x + 10.0, piece.y + 20.0));
    let edits = s.saved().objects;
    assert!(matches!(edits[0].edit, ObjectAction::Moved { .. }));
}

#[test]
fn a_press_beside_a_replaced_piece_is_for_the_tool_of_the_level() {
    let mut s = setup();
    let piece = piece(&s.h);
    s.level(Key::Num7);
    s.click(piece.x, piece.y);
    s.key(Key::G);
    let model = piece.model.clone();
    let press = |p: WorldPoint| ViewEvent::Press {
        at: p,
        modifiers: Modifiers::NONE,
        on: Pointed::flat(p),
    };
    let object = s.h.state().built_object(&piece.id).unwrap();
    let app = s.h.state_mut();
    app.edit_built(&object, ObjectAction::Replaced { model })
        .unwrap();
    let mut takes = |p| crate::gui::edit::built::move_event(app, &press(p));
    assert!(!takes(nowhere()), "it is not on the piece");
    assert!(takes(at(piece.x, piece.y)));
    assert!(app.built_drag.is_none());
}

#[test]
fn an_edit_made_during_a_move_on_the_map_stays() {
    let mut s = setup();
    let piece = piece(&s.h);
    s.level(Key::Num7);
    s.click(piece.x, piece.y);
    s.key(Key::G);
    let object = s.h.state().built_object(&piece.id).unwrap();
    let (from, to) = (at(piece.x, piece.y), at(piece.x + 10.0, piece.y + 20.0));
    let moved = ObjectAction::Moved {
        at: (47.544, 12.9724),
        yaw_deg: 12.0,
    };
    let replaced = ObjectAction::Replaced {
        model: piece.model.clone(),
    };
    for theirs in [moved, replaced, ObjectAction::Deleted] {
        s.send(&[ViewEvent::Press {
            at: from,
            modifiers: Modifiers::NONE,
            on: Pointed::flat(from),
        }]);
        assert!(s.h.state().built_drag.is_some(), "{theirs:?}");
        let app = s.h.state_mut();
        app.edit_built(&object, theirs.clone()).unwrap();
        s.send(&[ViewEvent::Release {
            at: to,
            modifiers: Modifiers::NONE,
            on: Pointed::flat(to),
        }]);
        assert_eq!(s.saved().objects[0].edit, theirs);
        s.h.state_mut()
            .change_built(&object, &BuiltChange::Reset)
            .unwrap();
        s.h.run_steps(1);
    }
}

#[test]
fn x_deletes_a_built_piece() {
    let mut s = setup();
    let piece = piece(&s.h);
    s.level(Key::Num7);
    s.click(piece.x, piece.y);
    s.key(Key::X);
    let edits = s.saved().objects;
    assert_eq!(edits.len(), 1, "{edits:?}");
    assert_eq!(edits[0].object, piece.id);
    assert_eq!(edits[0].edit, ObjectAction::Deleted);
    // what was taken away stays visible: a dashed quiet outline where it was
    let shapes = s.h.state().built_shapes();
    let removed = shapes
        .iter()
        .find_map(|shape| match shape {
            OverlayShape::Outline {
                points,
                removed: true,
                ..
            } => Some(points.clone()),
            _ => None,
        })
        .expect("the outline of the piece that is gone");
    assert!(!removed.is_empty(), "the footprint it had");
    assert!(
        removed
            .iter()
            .any(|p| (p.x - piece.x).hypot(p.y - piece.y) < 40.0),
        "where it was"
    );
    // one step
    s.key_with(Modifiers::CTRL, Key::Z);
    assert_eq!(s.saved().objects.len(), 0, "the edit is gone");
}

#[test]
fn reset_removes_the_edit() {
    let mut s = setup();
    let piece = piece(&s.h);
    s.level(Key::Num7);
    s.click(piece.x, piece.y);
    s.key(Key::X);
    assert_eq!(s.saved().objects.len(), 1);
    // the properties are under the stack; level 7's layer row puts Reset below the fold of the test's window
    s.h.get_by_role_and_label(Role::Button, "Reset")
        .scroll_to_me();
    s.h.run_steps(3);
    s.h.get_by_role_and_label(Role::Button, "Reset").click();
    s.h.run_steps(3);
    assert_eq!(s.saved().objects.len(), 0, "the build generates it again");
    // one step
    s.key_with(Modifiers::CTRL, Key::Z);
    assert_eq!(s.saved().objects.len(), 1);
}

/// The empty corner of the map, where the house of a test stands: nothing of the roads is near it.
const EMPTY: (f64, f64) = (30.0, 30.0);

#[test]
fn a_building_can_be_moved_and_deleted() {
    let mut s = setup_with_the_models();
    s.with_built_objects(vec![a_building(
        building_part(123, 0),
        HOUSE,
        EMPTY.0,
        EMPTY.1,
    )]);
    s.level(Key::Num7);
    // a click three metres off its origin is on the house: it is picked by the outline its model has
    s.click(EMPTY.0, EMPTY.1 + 3.0);
    assert_eq!(
        s.target(),
        Some(Target::Built(building_part(123, 0))),
        "the house under the click"
    );
    // G moves it, as a pole
    s.key(Key::G);
    s.drag((EMPTY.0, EMPTY.1 + 3.0), (EMPTY.0 + 10.0, EMPTY.1 + 23.0));
    let edits = s.saved().objects;
    assert_eq!(edits.len(), 1, "{edits:?}");
    assert_eq!(edits[0].object, building_part(123, 0));
    assert_eq!(edits[0].generated_model, HOUSE, "the model it had");
    let ObjectAction::Moved { at, .. } = edits[0].edit else {
        panic!("not moved: {:?}", edits[0].edit);
    };
    let (x, y) = s.position(at);
    assert!(
        (x - (EMPTY.0 + 10.0)).hypot(y - (EMPTY.1 + 20.0)) < 0.01,
        "where the drag let go: {x} {y}"
    );
    let (gx, gy) = s.position(edits[0].generated_at);
    assert!(
        (gx - EMPTY.0).hypot(gy - EMPTY.1) < 0.01,
        "pinned where the build put it: {gx} {gy}"
    );
    s.key_with(Modifiers::CTRL, Key::Z);
    assert_eq!(s.saved().objects.len(), 0, "the move is gone");
    // X takes it away
    s.click(EMPTY.0, EMPTY.1 + 3.0);
    s.key(Key::X);
    let edits = s.saved().objects;
    assert_eq!(edits.len(), 1, "{edits:?}");
    assert_eq!(edits[0].object, building_part(123, 0));
    assert_eq!(edits[0].edit, ObjectAction::Deleted);
    // and Reset brings it back, as for a pole
    s.h.get_by_role_and_label(Role::Button, "Reset")
        .scroll_to_me();
    s.h.run_steps(3);
    s.h.get_by_role_and_label(Role::Button, "Reset").click();
    s.h.run_steps(3);
    assert_eq!(s.saved().objects.len(), 0, "the edit is gone");
}

#[test]
fn a_building_says_which_element_of_openstreetmap_it_comes_from() {
    let mut h = Harness::builder().with_size((320.0, 600.0)).build_ui_state(
        |ui, state: &mut (ObjectId, Option<BuiltChange>)| {
            let object = GeneratedObject {
                id: state.0.clone(),
                model: HOUSE.to_string(),
                x: 700.0,
                y: 700.0,
                yaw: 0.0,
                scale: 1.0,
            };
            if let Some(change) = built_properties(ui, &object, None, None) {
                state.1 = Some(change);
            }
        },
        (building_part(123, 0), None),
    );
    h.run_steps(3);
    assert!(
        h.query_by_label("Building from OpenStreetMap way 123")
            .is_some(),
        "the way it comes from"
    );
    let mut relation = Harness::builder().with_size((320.0, 600.0)).build_ui_state(
        |ui, state: &mut ObjectId| {
            let object = GeneratedObject {
                id: state.clone(),
                model: HOUSE.to_string(),
                x: 700.0,
                y: 700.0,
                yaw: 0.0,
                scale: 1.0,
            };
            built_properties(ui, &object, None, None);
        },
        "building/relation/7/0".parse().expect("an object id"),
    );
    relation.run_steps(3);
    assert!(
        relation
            .query_by_label("Building from OpenStreetMap relation 7")
            .is_some(),
        "a relation is named as such"
    );
    assert!(
        relation
            .query_by_label_contains("Built by the road stretch")
            .is_none(),
        "a building is built for no road stretch"
    );
}

#[test]
fn a_palace_is_picked_as_one_building() {
    let mut s = setup_with_the_models();
    // a palace of three town houses in a row, wall to wall: three parts of ONE building
    let parts = [(0_u32, 30.0), (1, 39.5), (2, 49.0)];
    s.with_built_objects(
        parts
            .iter()
            .map(|&(slot, x)| a_building(building_part(900, slot), HOUSE, x, EMPTY.1))
            .collect(),
    );
    let places: Vec<(f64, f64)> = parts.iter().map(|&(_, x)| (x, EMPTY.1)).collect();
    s.level(Key::Num7);
    // a click on the last part selects the whole building: slot 0 of it
    s.click(49.0, EMPTY.1 + 3.0);
    assert_eq!(
        s.target(),
        Some(Target::Built(building_part(900, 0))),
        "a part of a palace is no building of its own"
    );
    // every part is outlined while the building is selected
    assert_eq!(
        outlines_at(&s, &places, Some(true), false),
        3,
        "every part of the selected palace"
    );
    // and the move takes the whole of it
    s.key(Key::G);
    s.drag((49.0, EMPTY.1 + 3.0), (49.0, EMPTY.1 + 23.0));
    let edits = s.saved().objects;
    assert_eq!(edits.len(), 1, "{edits:?}");
    assert_eq!(edits[0].object, building_part(900, 0));
    s.key_with(Modifiers::CTRL, Key::Z);
    assert_eq!(s.saved().objects.len(), 0);
    // X takes the whole building away, one edit for the palace
    s.click(49.0, EMPTY.1 + 3.0);
    s.key(Key::X);
    let edits = s.saved().objects;
    assert_eq!(edits.len(), 1, "{edits:?}");
    assert_eq!(edits[0].object, building_part(900, 0));
    assert_eq!(edits[0].edit, ObjectAction::Deleted);
    // and every part of it stays outlined where it was
    assert_eq!(
        outlines_at(&s, &places, None, true),
        3,
        "every part of the palace that is gone"
    );
}

#[test]
fn a_deleted_piece_is_outlined_after_the_roads_are_built_again() {
    let mut s = setup();
    let piece = piece(&s.h);
    s.level(Key::Num7);
    s.click(piece.x, piece.y);
    s.key(Key::X);
    assert_eq!(s.saved().objects.len(), 1, "the piece is deleted");
    // the build lays the roads again without it
    s.h.state_mut().reload_roads();
    wait_for_the_roads(s.h.state_mut());
    assert!(
        !s.h.state()
            .built_objects()
            .iter()
            .any(|object| object.id == piece.id),
        "the build does not generate the deleted piece any more"
    );
    // what was taken away stays visible: the edit says where it was
    let shapes = s.h.state().built_shapes();
    let removed = shapes
        .iter()
        .find_map(|shape| match shape {
            OverlayShape::Outline {
                points,
                removed: true,
                ..
            } => Some(points.clone()),
            _ => None,
        })
        .expect("the outline of the piece that is gone");
    assert!(!removed.is_empty(), "the footprint it had");
    assert!(
        removed
            .iter()
            .any(|p| (p.x - piece.x).hypot(p.y - piece.y) < 40.0),
        "where it was"
    );
}

#[test]
fn a_click_further_along_a_built_piece_picks_it_at_a_half_scale() {
    let mut s = setup_at(false, 0.5);
    let piece = piece_with_a_clear_far_end(&s.h);
    let (east, north) = far_end(&s.h, &piece);
    let at = (piece.x + east, piece.y + north);
    s.level(Key::Num7);
    s.click(at.0, at.1);
    assert_eq!(
        s.target(),
        Some(Target::Built(piece.id.clone())),
        "the piece keeps the size the game gives it, also on a map of half the real extent"
    );
    // and Move presses there too
    s.key(Key::G);
    s.drag(at, (at.0 + 10.0, at.1 + 20.0));
    let edits = s.saved().objects;
    assert_eq!(edits.len(), 1, "{edits:?}");
    assert_eq!(edits[0].object, piece.id);
}

#[test]
fn a_built_piece_is_outlined_at_its_game_size_on_a_half_scale_map() {
    let mut s = setup_at(false, 0.5);
    let piece = longest_piece(&s.h);
    s.level(Key::Num7);
    s.click(piece.x, piece.y);
    assert_eq!(s.target(), Some(Target::Built(piece.id.clone())));
    let points =
        s.h.state()
            .built_shapes()
            .into_iter()
            .find_map(|shape| match shape {
                OverlayShape::Outline {
                    points,
                    selected: true,
                    ..
                } => Some(points),
                _ => None,
            })
            .expect("the outline of the selected piece");
    let (sin, cos) = piece.yaw.sin_cos();
    let reach = points
        .iter()
        .map(|p| ((p.x - piece.x) * sin + (p.y - piece.y) * cos).abs())
        .fold(0.0_f64, f64::max);
    let half = half_length(&s.h, &piece.model);
    assert!(
        (reach - half).abs() < 0.5,
        "the outline reaches {reach:.1} m along the piece, not the {half:.1} m of its game size"
    );
}

#[test]
fn picking_a_model_with_a_piece_selected_offers_replace() {
    let mut s = setup();
    let piece = piece(&s.h);
    let model = bridge_model(&s.h);
    s.level(Key::Num7);
    s.click(piece.x, piece.y);
    s.pick(&model.name);
    assert_eq!(
        s.target(),
        Some(Target::Built(piece.id.clone())),
        "the piece keeps its properties while a model is picked"
    );
    s.h.get_by_role_and_label(Role::Button, "Replace with the picked model")
        .click();
    s.h.run_steps(3);
    let edits = s.saved().objects;
    assert_eq!(edits.len(), 1, "{edits:?}");
    assert_eq!(edits[0].object, piece.id);
    assert_eq!(
        edits[0].edit,
        ObjectAction::Replaced {
            model: model.path.clone()
        }
    );
    assert_eq!(
        edits[0].generated_model, piece.model,
        "the model the build placed it with"
    );
}

#[test]
fn a_general_model_on_a_generated_object_has_its_outline_and_no_port_ticks() {
    let game = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    super::models::write_game(game.path());
    let (from, to) = (game.path().to_path_buf(), cache.path().to_path_buf());
    let mut s = setup_of(false, 1.0, |app| {
        app.with_model_loader(Arc::new(move |_, _| {
            ModelCatalog::open(&from, &[], "english", &to)
                .map_err(|e| ModelsError::other(e.to_string()))
        }))
    });
    let piece = piece(&s.h);
    let ticks = |s: &Setup| {
        s.h.state()
            .built_shapes()
            .iter()
            .filter(|shape| matches!(shape, OverlayShape::Tick { .. }))
            .count()
    };
    let outline = |s: &Setup, gone: bool| {
        s.h.state()
            .built_shapes()
            .into_iter()
            .find_map(|shape| match shape {
                OverlayShape::Outline {
                    points, removed, ..
                } if removed == gone => Some(points),
                _ => None,
            })
            .expect("an outline")
    };
    s.level(Key::Num7);
    s.click(piece.x, piece.y);
    assert_eq!(ticks(&s), 2, "a road piece has its two ports");
    s.pick("Red house");
    s.h.get_by_role_and_label(Role::Button, "Replace with the picked model")
        .click();
    s.h.run_steps(3);
    s.h.state_mut().reload_roads();
    wait_for_the_roads(s.h.state_mut());
    s.h.run_steps(3);
    let house = "dz\\structures\\residential\\house.p3d";
    assert!(
        s.h.state()
            .built_objects()
            .iter()
            .any(|o| o.id == piece.id && o.model == house),
        "the build put the house there"
    );
    assert_eq!(outline(&s, false).len(), 4, "the box of the house");
    assert_eq!(ticks(&s), 0, "a house has no ports");
    // a generated object that is a general model and is taken away keeps its outline
    let generated_model = house.to_string();
    let frame = s.frame();
    let at = frame.to_geo(piece.x, piece.y).unwrap();
    let new = NewObjectEdit {
        object: piece.id.clone(),
        generated_model,
        generated_at: at,
        generated_yaw_deg: piece.yaw.to_degrees(),
        edit: ObjectAction::Deleted,
        by: By::User,
    };
    s.h.state_mut()
        .edit_objects(|objects, _| objects.set_object_edit(new))
        .unwrap();
    s.h.run_steps(3);
    assert_eq!(outline(&s, true).len(), 4, "the box of the house");
}

/// The project with the models of a small game and the plants of Náves read.
pub(super) fn setup_with_the_models() -> Setup {
    let game = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    super::models::write_game(game.path());
    setup_of(false, 1.0, |app| {
        app.with_model_loader(Arc::new(move |_, _| {
            ModelCatalog::open(game.path(), &[], "english", cache.path())
                .map_err(|e| ModelsError::other(e.to_string()))
        }))
    })
}

#[test]
fn a_library_plant_is_placed_with_the_place_tool() {
    let mut s = setup_with_the_models();
    s.level(Key::Num7);
    s.pick("b_pinusmugo_flat");
    assert_eq!(s.h.state().tool, ToolId::ADD);
    s.click(650.0, 550.0);
    let saved = s.saved();
    assert_eq!(saved.models.len(), 1);
    assert_eq!(saved.models[0].model, LIBRARY[0].path);
    let (x, y) = s.position(saved.models[0].at);
    assert!((x - 650.0).hypot(y - 550.0) < 0.01, "{x} {y}");
    assert_eq!(saved.objects.len(), 0, "nothing is replaced");
}

#[test]
fn a_library_plant_can_replace_a_tree_and_is_not_offered_as_a_plain_object() {
    let mut s = setup_with_the_models();
    s.level(Key::Num7);
    // it is one of the plants, not of the props or the other models
    let group = "Plants: Náves plants";
    for plant in &LIBRARY {
        let id = format!("model.{}", plant.path);
        let item = s.h.state_mut().item_by_id(&id).expect("in the browser");
        assert_eq!(item.group, group);
        assert_eq!(item.source, ItemSource::Library);
        let meta = item.meta.as_ref().unwrap();
        assert_eq!(meta.category, Category::Plants);
        assert_eq!(meta.mod_name, None);
        let size = if plant.path.contains("flat") {
            "3.0×3.0 m"
        } else {
            "3.5×3.5 m"
        };
        assert_eq!(meta.size.as_deref(), Some(size));
        let Thumbnail::Footprint { outline } = &item.thumbnail else {
            panic!("{:?}", item.thumbnail)
        };
        assert_eq!(outline.len(), 4, "the outline of its box");
        let on_the_map = s.h.state().footprint(None, plant.path);
        assert_eq!(on_the_map.map(|outline| outline.len()), Some(4));
    }
    let shown = |s: &mut Setup, chip: Category| {
        s.h.state_mut().palette.chip = Some(chip);
        let found = s.h.state_mut().found(Level::Objects);
        s.h.state_mut().palette.chip = None;
        found.items.iter().any(|i| i.group == group)
    };
    assert!(shown(&mut s, Category::Plants));
    assert!(!shown(&mut s, Category::Buildings));

    // the map of these tests is made without plants: the test puts a tree into what the editor holds
    let tree = PlacedObject {
        id: Some(format!("{TREE_PRESET}/forest:1:1/4").parse().unwrap()),
        model: "dz\\plants\\tree\\t_oak.p3d".to_string(),
        x: 20.0,
        y: 20.0,
        yaw: 0.0,
        scale: 1.0,
    };
    let app = s.h.state_mut();
    let mut changed = (*app.generated_roads().unwrap()).clone();
    changed.vegetation = vec![tree.clone()];
    app.tree_index = TreeIndex::new(&changed.vegetation);
    app.roads = RoadsState::Ready(Arc::new(changed));
    app.panel.on.insert(MapLayer::Trees);
    s.fake.borrow_mut().focus = Some(ViewFocus {
        center: at(tree.x, tree.y),
        span_m: 100.0,
    });
    s.h.run_steps(3);
    s.click(tree.x, tree.y);
    assert_eq!(s.target(), tree.id.clone().map(Target::Built));
    s.pick("b_pinusmugo_full");
    let row = s.h.state_mut().item.clone();
    assert_eq!(row, Some(format!("model.{}", LIBRARY[1].path)));
    // the panel is low here: the button is at its lower edge
    s.h.get_by_role_and_label(Role::Button, "Replace with the picked model")
        .scroll_to_me();
    s.h.run_steps(3);
    s.h.get_by_role_and_label(Role::Button, "Replace with the picked model")
        .click();
    s.h.run_steps(3);
    let edits = s.saved();
    assert!(edits.models.is_empty(), "nothing is placed beside it");
    assert_eq!(Some(&edits.objects[0].object), tree.id.as_ref());
    assert_eq!(
        edits.objects[0].edit,
        ObjectAction::Replaced {
            model: LIBRARY[1].path.to_string()
        }
    );
}

#[test]
fn alt_click_on_a_bridge_selects_its_span() {
    let mut s = setup_with_a_bridge();
    let span = span(&s.h);
    s.level(Key::Num4);
    s.alt_click(span.at.0, span.at.1);
    let picked =
        s.h.state()
            .selection
            .clone()
            .expect("the bridge under the Alt+click is picked");
    assert_eq!(picked.level, Level::Roads);
    assert_eq!(picked.target, Some(Target::Span(span.id.clone())));
    // the status line says what to do with it, and so does the panel
    assert!(
        s.h.query_all_by_label(SPAN_STATUS).count() >= 1,
        "{SPAN_STATUS}"
    );
    // without Alt the source way comes first, as before
    s.click(span.at.0, span.at.1);
    assert!(
        !matches!(s.target(), Some(Target::Span(_))),
        "a plain click does not pick a span: {:?}",
        s.target()
    );
}

#[test]
fn picking_a_bridge_replaces_the_selected_span() {
    let (s, span) = replaced_span();
    let bridges = s.saved().bridges;
    assert_eq!(bridges.len(), 1, "{bridges:?}");
    let bridge = &bridges[0];
    let (x, y) = s.position(bridge.at);
    assert!(
        (x - span.at.0).hypot(y - span.at.1) < 0.01,
        "the middle of the span: {x} {y}"
    );
    let ways: Vec<i64> = bridge.ways.iter().filter_map(|way| way.raw()).collect();
    assert_eq!(ways, span.ways, "the ways the span was made from");
    // and no scale: the model is laid at its own size
    let file = std::fs::read_to_string(s.dir.join("edits/objects.toml")).unwrap();
    assert!(!file.contains("scale"), "{file}");
    // the properties say what replaced it
    assert!(
        s.h.query_by_label_contains("Replaced by").is_some(),
        "the panel names the model"
    );
}

#[test]
fn span_offset_and_earthwork_are_one_edit_each() {
    let (mut s, span) = replaced_span();
    s.h.state_mut()
        .change_span(&span, &SpanChange::Offset(0.5))
        .unwrap();
    let bridges = s.saved().bridges;
    assert_eq!(
        bridges.len(),
        1,
        "a change of a span is a change of its entry"
    );
    assert!((bridges[0].offset_m - 0.5).abs() < 1e-9, "{:?}", bridges[0]);
    s.h.state_mut()
        .change_span(&span, &SpanChange::Earthwork(Earthwork::None))
        .unwrap();
    assert_eq!(s.saved().bridges[0].earthwork, Earthwork::None);
    // one step each
    s.h.state_mut().undo();
    assert_eq!(s.saved().bridges[0].earthwork, Earthwork::Fit);
    s.h.state_mut().undo();
    assert!((s.saved().bridges[0].offset_m).abs() < 1e-9);
}

#[test]
fn span_reset() {
    let (mut s, _span) = replaced_span();
    assert_eq!(s.saved().bridges.len(), 1);
    // the properties are under the stack, below the fold of the test's window
    s.h.get_by_role_and_label(Role::Button, "Reset")
        .scroll_to_me();
    s.h.run_steps(3);
    s.h.get_by_role_and_label(Role::Button, "Reset").click();
    s.h.run_steps(3);
    assert!(
        s.saved().bridges.is_empty(),
        "the bridge is built as generated"
    );
    // one step
    s.h.state_mut().undo();
    assert_eq!(s.saved().bridges.len(), 1);
}

/// A generated object of a stretch, for the properties on their own.
fn a_piece() -> GeneratedObject {
    GeneratedObject {
        id: "road/123:1-5/4".parse().expect("a well-formed object id"),
        model: "dz\\gear\\roads\\naves_asf2.p3d".to_string(),
        x: 700.0,
        y: 700.0,
        yaw: 0.0,
        scale: 1.0,
    }
}

/// The edit of `a_piece`: taken away.
fn a_deletion(object: &GeneratedObject) -> ObjectEdit {
    ObjectEdit {
        id: 4,
        object: object.id.clone(),
        generated_model: object.model.clone(),
        generated_at: (47.55, 12.97),
        generated_yaw_deg: 0.0,
        edit: ObjectAction::Deleted,
        by: By::User,
    }
}

#[test]
fn the_built_properties_have_names() {
    let object = a_piece();
    let edit = a_deletion(&object);
    let mut h = Harness::builder().with_size((320.0, 600.0)).build_ui_state(
        |ui, state: &mut (GeneratedObject, ObjectEdit, Option<BuiltChange>)| {
            let change = built_properties(
                ui,
                &state.0,
                Some(&state.1),
                Some("dz\\gear\\bridges\\naves_bridge.p3d"),
            );
            if change.is_some() {
                state.2 = change;
            }
        },
        (object, edit, None),
    );
    h.run_steps(3);
    for name in ["Replace with the picked model", "Reset"] {
        assert_eq!(
            h.query_all_by_label(name).count(),
            1,
            "{name} names exactly one widget"
        );
    }
    assert!(
        h.query_by_label("Built by the road stretch 123:1-5")
            .is_some(),
        "the stretch it was built for"
    );
    assert!(
        h.query_by_label_contains("naves_asf2").is_some(),
        "its name"
    );
    // no model picked: the replacement waits for one
    let mut bare = Harness::builder().with_size((320.0, 600.0)).build_ui_state(
        |ui, state: &mut (GeneratedObject, ObjectEdit)| {
            built_properties(ui, &state.0, Some(&state.1), None);
        },
        (a_piece(), a_deletion(&a_piece())),
    );
    bare.run_steps(3);
    assert_eq!(
        bare.query_all_by_label("Replace with the picked model")
            .count(),
        1
    );
    // and Reset is the change it offers
    h.get_by_role_and_label(Role::Button, "Reset").click();
    h.run_steps(3);
    assert_eq!(h.state().2, Some(BuiltChange::Reset));
}

/// A bridge span of a stretch, for the properties on their own.
fn a_span() -> BuiltSpan {
    BuiltSpan {
        id: "123:1-5/bridge0".to_string(),
        ways: vec![11],
        at: (700.0, 700.0),
        heading: 0.0,
        length: 42.0,
        deck: 100.0,
        width: 6.0,
        ports: [(700.0, 679.0), (700.0, 721.0)],
        port_decks: [100.0, 100.0],
        objects: Vec::new(),
        kind: "Concrete panels".to_string(),
    }
}

/// A bridge replacement of `a_span`.
fn a_replacement() -> BridgeReplacement {
    BridgeReplacement {
        id: 9,
        at: (47.55, 12.97),
        ways: vec![ElementId::Osm(11)],
        model: "dz\\gear\\bridges\\naves_bridge.p3d".to_string(),
        scale: None,
        yaw_deg: None,
        offset_m: 0.0,
        earthwork: Earthwork::Fit,
        by: By::User,
    }
}

#[test]
fn the_span_properties_have_names() {
    let mut h = Harness::builder().with_size((320.0, 600.0)).build_ui_state(
        |ui, state: &mut (BuiltSpan, Option<BridgeReplacement>, Option<SpanChange>)| {
            let change = span_properties(ui, &state.0, state.1.as_ref());
            if change.is_some() {
                state.2 = change;
            }
        },
        (a_span(), Some(a_replacement()), None),
    );
    h.run_steps(3);
    for name in ["Height offset", "Shape the ground to fit", "Reset"] {
        assert_eq!(
            h.query_all_by_label(name).count(),
            1,
            "{name} names exactly one widget"
        );
    }
    for gone in ["Scale", "Fit the bridge to the span"] {
        assert_eq!(
            h.query_all_by_label(gone).count(),
            0,
            "{gone} is gone: a bridge stands at the model's own size"
        );
    }
    assert!(
        h.query_by_label("Concrete panels, 42 m").is_some(),
        "what the span is"
    );
    assert!(h.query_by_label_contains("Replaced by").is_some());
}

#[test]
fn a_span_without_a_replacement_only_says_what_to_do() {
    let mut h = Harness::builder().with_size((320.0, 600.0)).build_ui_state(
        |ui, state: &mut (BuiltSpan, Option<SpanChange>)| {
            let change = span_properties(ui, &state.0, None);
            if change.is_some() {
                state.1 = change;
            }
        },
        (a_span(), None),
    );
    h.run_steps(3);
    assert!(h.query_by_label(SPAN_STATUS).is_some(), "{SPAN_STATUS}");
    assert_eq!(
        h.query_all_by_label("Reset").count(),
        0,
        "there is nothing to reset"
    );
}

impl Setup {
    /// A click at the ground point `at` with the object `key` in front of it.
    fn click_through(&mut self, at: WorldPoint, key: ObjectKey, modifiers: Modifiers) {
        let on = Pointed {
            at,
            z: Some(3.0),
            hit: Hit::Object(key),
            footing: crate::gui::viewport::Footing::Here,
            has_ground: true,
        };
        self.send(&[ViewEvent::Click { at, modifiers, on }]);
    }
}

/// A point of the map with nothing built near it.
fn nowhere() -> WorldPoint {
    at(30.0, 30.0)
}

#[test]
fn a_click_on_the_box_of_a_built_object_selects_it() {
    let mut s = setup();
    let piece = piece(&s.h);
    s.level(Key::Num7);
    s.click_through(
        nowhere(),
        ObjectKey::Built(piece.id.clone()),
        Modifiers::NONE,
    );
    assert_eq!(s.target(), Some(Target::Built(piece.id.clone())));
    // on the Roads level it is the road piece there
    s.level(Key::Num4);
    s.h.state_mut().selection = None;
    s.click_through(
        nowhere(),
        ObjectKey::Built(piece.id.clone()),
        Modifiers::NONE,
    );
    let selection = s.h.state().selection.clone().expect("the piece is picked");
    assert_eq!(selection.level, Level::Roads);
    assert_eq!(
        selection.origin,
        Some(format!("Generated from {}.", piece.id))
    );
}

#[test]
fn on_the_roads_level_the_source_way_comes_before_the_box() {
    let mut s = setup();
    let piece = piece(&s.h);
    let way = bridge_candidates(s.h.state()).pop().expect("a road");
    let session = s.h.state().edit.session().unwrap();
    let projected = session
        .projected()
        .iter()
        .find(|w| w.id == way.id)
        .expect("the way is on the map");
    let point = projected.points[0].1;
    s.level(Key::Num4);
    s.click_through(point, ObjectKey::Built(piece.id.clone()), Modifiers::NONE);
    assert!(
        matches!(s.target(), Some(Target::Way(_) | Target::Node { .. })),
        "{:?}",
        s.target()
    );
}

#[test]
fn move_takes_the_built_object_the_pointer_is_on() {
    let mut s = setup();
    let piece = piece(&s.h);
    s.level(Key::Num7);
    s.click(piece.x, piece.y);
    s.key(Key::G);
    let from = nowhere();
    let to = at(from.x + 10.0, from.y + 20.0);
    s.send(&[
        ViewEvent::Press {
            at: from,
            modifiers: Modifiers::NONE,
            on: Pointed {
                at: from,
                z: Some(3.0),
                hit: Hit::Object(ObjectKey::Built(piece.id.clone())),
                footing: crate::gui::viewport::Footing::Here,
                has_ground: true,
            },
        },
        ViewEvent::Release {
            at: to,
            modifiers: Modifiers::NONE,
            on: Pointed::flat(to),
        },
    ]);
    let edits = s.saved().objects;
    assert_eq!(edits.len(), 1, "{edits:?}");
    let ObjectAction::Moved { at, .. } = edits[0].edit else {
        panic!("not moved: {:?}", edits[0].edit);
    };
    let (x, y) = s.position(at);
    assert!(
        (x - piece.x - 10.0).abs() < 0.05 && (y - piece.y - 20.0).abs() < 0.05,
        "{x} {y} from {piece:?}"
    );
}

#[test]
fn a_click_on_the_box_of_a_bridge_replacement_selects_its_span() {
    let (mut s, span) = replaced_span();
    let id = s.saved().bridges[0].id;
    s.h.state_mut().tool = ToolId::SELECT;
    s.h.state_mut().selection = None;
    s.level(Key::Num4);
    s.click_through(nowhere(), ObjectKey::Bridge(id), Modifiers::NONE);
    assert_eq!(s.target(), Some(Target::Span(span.id)));
}

/// The piece of the last build whose id and data are checked: what the Roads level shows for `object` is its own.
fn roads_selection_of(s: &mut Setup, object: &GeneratedObject) -> Selection {
    s.h.state_mut().selection = None;
    s.click_through(
        nowhere(),
        ObjectKey::Built(object.id.clone()),
        Modifiers::NONE,
    );
    s.h.state()
        .selection
        .clone()
        .unwrap_or_else(|| panic!("{} is not picked", object.id))
}

fn row<'a>(selection: &'a Selection, name: &str) -> Option<&'a str> {
    selection
        .rows
        .iter()
        .find(|(n, _)| n == name)
        .map(|(_, v)| v.as_str())
}

#[test]
fn every_road_object_shows_its_own_data_on_the_roads_level() {
    let mut s = setup_with_a_bridge();
    s.level(Key::Num4);
    let generated = s.h.state().generated_roads().unwrap();
    let objects = s.h.state().built_objects();
    let checked = |id: &ObjectId| {
        generated
            .pieces
            .iter()
            .find(|p| p.id.feature == id.feature && p.id.slot == id.slot)
    };
    let (mut measured, mut unmeasured) = (Vec::new(), 0);
    for object in objects.iter().filter(|o| o.id.preset == "road") {
        let selection = roads_selection_of(&mut s, object);
        assert_eq!(selection.level, Level::Roads);
        assert_eq!(
            selection.origin,
            Some(format!("Generated from {}.", object.id))
        );
        let model = object.model.rsplit('\\').next().unwrap();
        assert_eq!(row(&selection, "Model"), Some(model), "{}", object.id);
        assert!((selection.at.x - object.x).abs() < 1e-9);
        if let Some(piece) = checked(&object.id) {
            let shown = format!("{:.0} m", piece.width);
            assert_eq!(row(&selection, "Width"), Some(shown.as_str()));
            measured.push(object);
        } else {
            // a bridge part or an end cap borrows no neighbour's numbers
            assert_eq!(row(&selection, "Width"), None, "{}", object.id);
            unmeasured += 1;
        }
    }
    assert!(unmeasured > 0, "bridge parts and end caps");
    // another row of a panel grid: its own object, the measurements of the first row
    let first = measured.first().expect("measured pieces");
    let row_id = ObjectId {
        preset: "road-1".to_string(),
        ..first.id.clone()
    };
    let at = (first.x + 3.0, first.y);
    super::objects::inject(s.h.state_mut(), &row_id, &first.model, at, 0.0);
    let second = s.h.state().built_object(&row_id).expect("injected");
    let selection = roads_selection_of(&mut s, &second);
    assert_eq!(selection.origin, Some(format!("Generated from {row_id}.")));
    let shown = format!("{:.0} m", checked(&row_id).expect("shared").width);
    assert_eq!(row(&selection, "Width"), Some(shown.as_str()));
}

/// The point of the source layer nearest to `at`: a bridge deck is laid a little off the line it was made from, so a
/// click on the deck is a click near the way under it, not exactly on it.
fn source_point_near(s: &Setup, at: (f64, f64)) -> WorldPoint {
    let session = s.h.state().edit.session().expect("the source is read");
    let nearest = session
        .projected()
        .iter()
        .flat_map(|way| way.points.iter().map(|&(_, point)| point))
        .min_by(|a, b| {
            let da = (a.x - at.0).hypot(a.y - at.1);
            let db = (b.x - at.0).hypot(b.y - at.1);
            da.total_cmp(&db)
        });
    nearest.expect("a source line under the deck")
}

#[test]
fn alt_click_on_a_deck_selects_its_span_whatever_the_ground_behind() {
    let mut s = setup_with_a_bridge();
    s.level(Key::Num4);
    let span = span(&s.h);
    let under = source_point_near(&s, span.at);
    let on = |key| Pointed {
        at: under,
        z: Some(100.0),
        hit: Hit::Object(key),
        footing: crate::gui::viewport::Footing::Here,
        has_ground: true,
    };
    let key = ObjectKey::Built(span.objects[0].clone());
    s.send(&[ViewEvent::Click {
        at: nowhere(),
        modifiers: Modifiers::ALT,
        on: on(key.clone()),
    }]);
    assert_eq!(s.target(), Some(Target::Span(span.id.clone())));
    // without Alt the way under the deck, not one at the ground point behind it
    s.level(Key::Num4);
    s.h.state_mut().selection = None;
    s.send(&[ViewEvent::Click {
        at: nowhere(),
        modifiers: Modifiers::NONE,
        on: on(key),
    }]);
    assert!(
        matches!(s.target(), Some(Target::Way(_) | Target::Node { .. })),
        "{:?}",
        s.target()
    );
}

#[test]
fn alt_click_on_an_object_over_a_deck_selects_the_object() {
    let mut s = setup_with_a_bridge();
    let span = span(&s.h);
    let new = super::models::placed(0, s.frame().to_geo(650.0, 550.0).unwrap(), "house.p3d");
    let id = {
        let new = naves_core::edits::objects::NewModel {
            model: new.model,
            at: new.at,
            yaw_deg: 0.0,
            pitch_deg: 0.0,
            roll_deg: 0.0,
            scale: 1.0,
            height: new.height,
            earthwork: None,
            by: By::User,
        };
        let app = s.h.state_mut();
        app.edit_objects(|objects, _| objects.add_model(new))
            .unwrap()
    };
    let piece = piece(&s.h);
    // the ray goes on through the object to the ground under the deck
    let behind = at(span.at.0, span.at.1);
    for (key, target) in [
        (ObjectKey::Placed(id), Target::Model(id)),
        (
            ObjectKey::Built(piece.id.clone()),
            Target::Built(piece.id.clone()),
        ),
    ] {
        s.level(Key::Num4);
        s.h.state_mut().selection = None;
        s.click_through(behind, key, Modifiers::ALT);
        assert_eq!(s.target(), Some(target));
    }
}

#[test]
fn a_click_on_a_box_whose_object_is_gone_selects_nothing_behind_it() {
    let mut s = setup_with_a_bridge();
    let span = span(&s.h);
    let piece = piece(&s.h);
    let gone = ObjectId {
        slot: 4_000_000,
        ..piece.id.clone()
    };
    let (on_piece, on_span) = (at(piece.x, piece.y), at(span.at.0, span.at.1));
    for (level, key, behind, modifiers) in [
        (
            Key::Num7,
            ObjectKey::Built(gone.clone()),
            on_piece,
            Modifiers::NONE,
        ),
        (Key::Num7, ObjectKey::Placed(99), on_piece, Modifiers::NONE),
        // the way under it is not taken either
        (
            Key::Num4,
            ObjectKey::Built(gone.clone()),
            on_piece,
            Modifiers::NONE,
        ),
        (
            Key::Num4,
            ObjectKey::Built(gone.clone()),
            on_span,
            Modifiers::ALT,
        ),
        (Key::Num4, ObjectKey::Bridge(99), on_span, Modifiers::ALT),
    ] {
        s.level(level);
        s.click(behind.x, behind.y);
        assert!(s.h.state().selection.is_some(), "there is something behind");
        s.click_through(behind, key.clone(), modifiers);
        assert_eq!(s.h.state().selection, None, "{key:?}");
    }
    // the Terrain level looks through the objects
    s.level(Key::Num1);
    s.click_through(on_piece, ObjectKey::Built(gone), Modifiers::NONE);
    let level = s.h.state().selection.as_ref().map(|s| s.level);
    assert_eq!(level, Some(Level::Terrain));
}

/// The picture of a palace picked as one building, for the report of the task: `task-15a-palace.png` beside its brief.
#[test]
#[ignore = "writes a picture to look at"]
fn picture_of_a_palace() {
    let mut s = setup_with_the_models();
    // three town houses wall to wall in the middle of the view: the parts of ONE building
    let parts = [(0_u32, 620.0), (1, 629.5), (2, 639.0)];
    s.with_built_objects(
        parts
            .iter()
            .map(|&(slot, x)| a_building(building_part(900, slot), HOUSE, x, 550.0))
            .collect(),
    );
    s.level(Key::Num7);
    // a click on the last part selects the whole of it, outlined part by part
    s.click(639.0, 553.0);
    picture(s.h.state_mut(), "task-15a-palace.png", |_| {});
}
