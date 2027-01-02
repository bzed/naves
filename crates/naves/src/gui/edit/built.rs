// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The objects the build made: the pieces, junctions and bridge parts of the last build of the roads, picked, moved,
//! deleted and replaced on the Objects level, and the bridge spans the Roads level replaces as a whole.
//!
//! An edit of a generated object is pinned to where the build put it and to the model it had, so that the next build
//! finds the object again; of a piece that was already replaced the build's object carries the replacement model, so
//! the pin of the earlier edit is kept. A bridge replacement is pinned to the middle of its span and to the ways the
//! span was made from, which is what the build matches its entries by.

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::ops::RangeInclusive;

use eframe::egui::{self, RichText};
use naves_core::buildings::{BUILDING_PRESET, BuildingId};
use naves_core::crosses::{CROSS_PRESET, SUMMIT_CROSS, cross_model};
use naves_core::edits::objects::{
    BridgeReplacement, NewBridge, NewObjectEdit, ObjectAction, ObjectEdit,
};
use naves_core::edits::{By, Earthwork, ElementId, ObjectEdits};
use naves_core::forestry::FOREST_PRESET;
use naves_core::heightmap::MapGeo;
use naves_core::objects::{GeneratedObject, ObjectId, PlacedObject};
use naves_core::power::POWER_PRESET;
use naves_core::power::models::{HV_TOWER, pole_model};
use naves_core::rocks::{ROCK_PRESET, is_big_rock};
use naves_core::vegetation::TREE_PRESET;
use naves_export::build::{has_own_origin, is_piece_preset};
use naves_export::generate::{BRIDGE_MATCH_M, BuiltSpan, Generated};
use naves_render::{Hit, ObjectKey};

use super::EditSession;
use super::gizmo_tool::Subject;
use super::hit::Target;
use super::overlay::OverlayShape;
use super::place;
use super::properties::{Number, gesture_value};
use crate::gui::NavesApp;
use crate::gui::levels::Level;
use crate::gui::levels::roads::{self, model_name};
use crate::gui::selection::Selection;
use crate::gui::theme::{checkbox, tokens};
use crate::gui::viewport::{ViewEvent, WorldPoint};

/// What the status line says while a bridge span is selected: the model that is picked in the list replaces it.
pub const SPAN_STATUS: &str = "Pick a bridge in the list to replace this one.";

/// How far above or below the deck a bridge replacement may stand, in real metres: the range `edits/objects.toml`
/// takes.
const SPAN_OFFSET_M: RangeInclusive<f64> = -100.0..=100.0;

/// What the properties of a generated object offer. Each is one edit, so one undo step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BuiltChange {
    /// The picked model in its place.
    ReplaceWith(String),
    /// Takes it away.
    Delete,
    /// Back to what the build generates.
    Reset,
}

/// What the properties of a bridge span offer. Each is one edit, so one undo step.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SpanChange {
    /// How far above the deck it stands, in real metres.
    Offset(f64),
    /// Whether the ground is shaped to it.
    Earthwork(Earthwork),
    /// Away with the replacement.
    Reset,
}

/// A generated object being moved: what the press found, until the release saves it.
#[derive(Debug, Clone)]
pub struct Drag {
    /// The object.
    pub object: GeneratedObject,
    /// Its edit at the press.
    pub edit: Option<ObjectEdit>,
    /// Where it stands, in map metres.
    pub origin: WorldPoint,
    /// Where the pointer went down.
    pub from: WorldPoint,
    /// The turn it has, in degrees clockwise from north.
    pub yaw_deg: f64,
}

/// The properties of the generated object `object`: the stretch it was built for, what the keys do to it, the model
/// that takes its place when one is picked in the list, and Reset once it is edited. Every widget's label is its
/// accessible name. Returns the change the person made, if any.
pub fn built_properties(
    ui: &mut egui::Ui,
    object: &GeneratedObject,
    edit: Option<&ObjectEdit>,
    picked_model: Option<&str>,
) -> Option<BuiltChange> {
    let mut change = None;
    ui.label(RichText::new(model_name(&object.model)).strong());
    ui.label(
        RichText::new(origin_of(&object.id, &object.model))
            .small()
            .color(tokens::INK_QUIET),
    );
    ui.add_space(6.0);
    match edit.map(|edit| &edit.edit) {
        Some(ObjectAction::Deleted) => {
            ui.label("Taken away. Reset brings it back.");
        }
        Some(ObjectAction::Replaced { model }) => {
            ui.label(
                RichText::new(format!("Replaced by {}", model_name(model)))
                    .color(tokens::INK_QUIET),
            );
        }
        Some(ObjectAction::Moved { .. }) | None => {
            ui.label(
                RichText::new("G moves it, X takes it away.")
                    .small()
                    .color(tokens::INK_QUIET),
            );
        }
    }
    ui.add_space(6.0);
    let replace = ui
        .add_enabled(
            picked_model.is_some(),
            egui::Button::new("Replace with the picked model"),
        )
        .on_hover_text(picked_model.map_or_else(
            || "Pick a model in the list first.".to_string(),
            |model| format!("{} takes its place.", model_name(model)),
        ));
    if replace.clicked()
        && let Some(model) = picked_model
    {
        change = Some(BuiltChange::ReplaceWith(model.to_string()));
    }
    if edit.is_some() && ui.button("Reset").clicked() {
        change = Some(BuiltChange::Reset);
    }
    change
}

/// The properties of the bridge span `span`: what it is, the model that replaced it, how high it stands, whether the
/// ground is shaped to it, and Reset. Every widget's label is its accessible name. Returns the change the person made,
/// if any.
pub fn span_properties(
    ui: &mut egui::Ui,
    span: &BuiltSpan,
    replacement: Option<&BridgeReplacement>,
) -> Option<SpanChange> {
    let mut change = None;
    ui.label(RichText::new(format!("{}, {:.0} m", span.kind, span.length)).strong());
    ui.label(
        RichText::new(format!("The bridge of {}", span.id))
            .small()
            .color(tokens::INK_QUIET),
    );
    let Some(replacement) = replacement else {
        ui.add_space(6.0);
        ui.label(RichText::new(SPAN_STATUS).color(tokens::INK_QUIET));
        return None;
    };
    ui.label(
        RichText::new(format!("Replaced by {}", model_name(&replacement.model)))
            .color(tokens::INK_QUIET),
    );
    ui.add_space(6.0);
    let id = replacement.id;
    egui::Grid::new(("span-properties", id))
        .num_columns(2)
        .spacing([10.0, 6.0])
        .show(ui, |ui| {
            let label = ui.label("Height offset");
            if let Some(metres) = gesture_value(
                ui,
                id,
                "offset",
                &label,
                replacement.offset_m,
                Number {
                    range: SPAN_OFFSET_M,
                    speed: 0.05,
                    suffix: " m",
                },
            ) {
                change = Some(SpanChange::Offset(metres));
            }
            ui.end_row();
        });
    let mut fit = replacement.earthwork == Earthwork::Fit;
    if checkbox(ui, &mut fit, "Shape the ground to fit")
        .on_hover_text(
            "Off: the bridge stands on the ground as it is, and the build shapes nothing for it.",
        )
        .changed()
    {
        change = Some(SpanChange::Earthwork(if fit {
            Earthwork::Fit
        } else {
            Earthwork::None
        }));
    }
    ui.add_space(6.0);
    if ui.button("Reset").clicked() {
        change = Some(SpanChange::Reset);
    }
    change
}

/// The objects of the build that are edited like any other: the pieces, poles and models, then the forest objects and
/// the crosses.
fn all_objects(generated: &Generated) -> impl Iterator<Item = &PlacedObject> {
    generated
        .objects
        .iter()
        .chain(&generated.forestry.objects)
        .chain(&generated.crosses.objects)
}

/// Whether objects of `preset` are marks in a close view, as trees are: trees and rocks.
pub(super) fn is_mark(preset: &str) -> bool {
    preset == TREE_PRESET || preset == ROCK_PRESET
}

/// Where a generated object comes from, for the line under its name: the road stretch of a piece, the fill of a tree, the kind of a rock,
/// the OpenStreetMap way or node of a pole or tower, told apart by `model`, the OpenStreetMap element of a building; for a forest
/// object the OpenStreetMap element it was mapped as, else the forest.
fn origin_of(id: &ObjectId, model: &str) -> String {
    if id.preset == TREE_PRESET {
        let fill = id.feature.split(':').next().unwrap_or(&id.feature);
        format!("Planted by the vegetation fill {fill}")
    } else if id.preset == ROCK_PRESET {
        if is_big_rock(id) {
            "Placed as a big rock".to_string()
        } else {
            "Placed as a stone".to_string()
        }
    } else if id.preset == CROSS_PRESET {
        // the straight cross of a summit, scaled to it, or one of the calvaries of a wayside cross or shrine
        if cross_model(model).is_some_and(|m| m.path == SUMMIT_CROSS.path) {
            "Placed on a summit".to_string()
        } else {
            format!("From OpenStreetMap {}", id.feature)
        }
    } else if id.preset == FOREST_PRESET {
        // a random object is named by kind and tile, as `beetle_trap:1:2`; a mapped one by its element
        if id.feature.contains(':') {
            "Placed in the forest".to_string()
        } else {
            format!("From OpenStreetMap {}", id.feature)
        }
    } else if id.preset == POWER_PRESET {
        // `node/<node>`, or `way/<way>` followed by where on the way the pole was added
        let element: Vec<&str> = id.feature.split('/').take(2).collect();
        let what = if pole_model(model).is_some_and(|m| m.path == HV_TOWER.path) {
            "Tower"
        } else {
            "Pole"
        };
        format!("{what} of the power line {}", element.join("/"))
    } else if id.preset == BUILDING_PRESET {
        // `way/123` or `relation/123`: the element OpenStreetMap has the building as
        format!(
            "Building from OpenStreetMap {}",
            id.feature.replacen('/', " ", 1)
        )
    } else {
        format!("Built by the road stretch {}", id.feature)
    }
}

/// The object id of the building `id` is a part of — its slot 0. A palace is several objects of one building, and the
/// build applies an edit of slot 0 only, so a part is picked, moved, replaced and deleted as the whole of it. `id`
/// itself for everything that is no building, and for the first part of one: borrowed, so that a map of tens of
/// thousands of objects costs no copy per frame.
#[must_use]
fn whole_of(id: &ObjectId) -> Cow<'_, ObjectId> {
    match BuildingId::named(id) {
        Some(building) if id.slot != 0 => Cow::Owned(building.object()),
        _ => Cow::Borrowed(id),
    }
}

/// A generated object of the last build, as a selection: its name, the stretch it was built for and where it is.
fn selection_of(object: &GeneratedObject) -> Selection {
    Selection {
        level: Level::Objects,
        title: model_name(&object.model),
        rows: vec![
            ("Model".to_string(), object.model.clone()),
            ("Generated from".to_string(), object.id.to_string()),
        ],
        origin: Some(format!("{}.", origin_of(&object.id, &object.model))),
        at: WorldPoint {
            x: object.x,
            y: object.y,
        },
        span_m: None,
        target: Some(Target::Built(object.id.clone())),
    }
}

/// A bridge span of the last build, as a selection: what it is, how long it is and the ways it was made from.
fn span_selection(span: &BuiltSpan) -> Selection {
    let ways = span
        .ways
        .iter()
        .map(i64::to_string)
        .collect::<Vec<_>>()
        .join(", ");
    Selection {
        level: Level::Roads,
        title: span.kind.clone(),
        rows: vec![
            ("Kind".to_string(), span.kind.clone()),
            ("Length".to_string(), format!("{:.0} m", span.length)),
            ("Ways".to_string(), ways),
        ],
        origin: Some(format!("The bridge of {}.", span.id)),
        at: WorldPoint {
            x: span.at.0,
            y: span.at.1,
        },
        span_m: Some(span.length.max(60.0)),
        target: Some(Target::Span(span.id.clone())),
    }
}

/// The generated object of the last build that a click at `at` picks: the nearest whose footprint — or, for a model
/// the catalogue has no size for, whose origin — is under the pointer.
#[must_use]
pub fn pick(app: &NavesApp, at: WorldPoint) -> Option<Selection> {
    let mut found: Option<(GeneratedObject, f64)> = None;
    for object in app.built_objects() {
        let origin = WorldPoint {
            x: object.x,
            y: object.y,
        };
        let unit = object.scale;
        if !app.piece_hit(&object.model, origin, object.yaw.to_degrees(), unit, at) {
            continue;
        }
        let distance = (at.x - origin.x).hypot(at.y - origin.y);
        if found.as_ref().is_none_or(|(_, best)| distance <= *best) {
            found = Some((object, distance));
        }
    }
    let (object, _) = found?;
    // a part of a palace is no object of its own: it is picked as the whole building
    let whole = whole_of(&object.id);
    Some(selection_of(&app.built_object(&whole).unwrap_or(object)))
}

/// The generated object `id` of the last build, a tree or rock too, as a selection of the Objects level.
#[must_use]
pub fn selection_by_id(app: &NavesApp, id: &ObjectId) -> Option<Selection> {
    Some(selection_of(&app.built_object(&whole_of(id))?))
}

/// The road, track or water object `id` of the last build, as a selection of the Roads level. [`None`] for an object
/// of another kind.
#[must_use]
pub fn road_selection(app: &NavesApp, id: &ObjectId) -> Option<Selection> {
    if !is_piece_preset(&id.preset) {
        return None;
    }
    let object = app.built_object(id)?;
    let generated = app.generated_roads()?;
    Some(roads::object_selection(&generated.pieces, &object))
}

/// The span of the last build that the generated object `id` is a part of, as a selection of the Roads level.
#[must_use]
pub fn span_of_object(app: &NavesApp, id: &ObjectId) -> Option<Selection> {
    let generated = app.generated_roads()?;
    let span = generated.spans.iter().find(|s| s.objects.contains(id))?;
    Some(span_selection(span))
}

/// The span that the bridge replacement `entry` replaces, as a selection of the Roads level.
#[must_use]
pub fn span_of_entry(app: &NavesApp, entry: u64) -> Option<Selection> {
    let session = app.edit.session()?;
    let (objects, frame) = (&session.source.objects, &session.source.frame);
    let generated = app.generated_roads()?;
    generated
        .spans
        .iter()
        .find(|span| replacement_of(objects, frame, span).is_some_and(|b| b.id == entry))
        .map(span_selection)
}

/// The tree or rock of the last build that a click at `at` picks: the nearest within the hit tolerance, while they are
/// shown (the layer is on and the view is close).
#[must_use]
pub fn pick_tree(app: &NavesApp, at: WorldPoint) -> Option<Selection> {
    app.tree_view()?;
    let generated = app.generated_roads()?;
    let near = (at.x, at.y);
    let tolerance = app.hit_tolerance_m();
    let tree = app
        .tree_index
        .nearest(&generated.vegetation, near, tolerance);
    let rock = app
        .rock_index
        .nearest(&generated.rocks.objects, near, tolerance);
    let distance = |o: &PlacedObject| (o.x - at.x).hypot(o.y - at.y);
    let found = tree
        .into_iter()
        .chain(rock)
        .min_by(|a, b| distance(a).total_cmp(&distance(b)))?;
    Some(selection_of(&generated_of(found)?))
}

/// A generated object of the build as the editor knows it; `None` for one without an id.
pub(super) fn generated_of(object: &PlacedObject) -> Option<GeneratedObject> {
    Some(GeneratedObject {
        id: object.id.clone()?,
        model: object.model.clone(),
        x: object.x,
        y: object.y,
        yaw: object.yaw,
        scale: object.scale,
    })
}

/// The bridge span of the last build that a click at `at` picks: inside its deck, or within the hit tolerance of its
/// middle. The nearest wins.
#[must_use]
pub fn pick_span(app: &NavesApp, at: WorldPoint) -> Option<Selection> {
    let generated = app.generated_roads()?;
    let tolerance = app.hit_tolerance_m();
    let mut found: Option<(&BuiltSpan, f64)> = None;
    for span in &generated.spans {
        let distance = (at.x - span.at.0).hypot(at.y - span.at.1);
        if distance > tolerance && !super::shapes::inside(at, &deck(span)) {
            continue;
        }
        if found.as_ref().is_none_or(|(_, best)| distance <= *best) {
            found = Some((span, distance));
        }
    }
    let (span, _) = found?;
    Some(span_selection(span))
}

/// The outline of the deck of `span`, in map metres: its ports, across its width.
fn deck(span: &BuiltSpan) -> Vec<WorldPoint> {
    let half = span.width / 2.0;
    let (sin, cos) = span.heading.sin_cos();
    // across the deck, to the left of where the road runs
    let across = (cos * half, -sin * half);
    let [from, to] = span.ports;
    [
        (from.0 - across.0, from.1 - across.1),
        (to.0 - across.0, to.1 - across.1),
        (to.0 + across.0, to.1 + across.1),
        (from.0 + across.0, from.1 + across.1),
    ]
    .into_iter()
    .map(|(x, y)| WorldPoint { x, y })
    .collect()
}

/// The two ticks across the ends of a piece that runs `length_m` map metres from `at` along `yaw_deg`: the mark an
/// edited way carries at its ends. Nothing for a piece whose length nobody knows.
fn end_marks(at: WorldPoint, yaw_deg: f64, length_m: Option<f64>) -> Vec<OverlayShape> {
    let Some(length) = length_m else {
        return Vec::new();
    };
    let (sin, cos) = yaw_deg.to_radians().sin_cos();
    let half = length / 2.0;
    super::overlay::end_ticks(&[
        WorldPoint {
            x: at.x + sin * half,
            y: at.y + cos * half,
        },
        WorldPoint {
            x: at.x - sin * half,
            y: at.y - cos * half,
        },
    ])
}

/// The distance between the ports of `model`, in the model's own metres: how far its catalogue outline reaches along
/// its length. `None` for a model the catalogue has no size for.
fn model_length(footprint: Option<Vec<(f64, f64)>>) -> Option<f64> {
    let outline = footprint?;
    let low = outline
        .iter()
        .map(|&(x, _)| x)
        .fold(f64::INFINITY, f64::min);
    let high = outline
        .iter()
        .map(|&(x, _)| x)
        .fold(f64::NEG_INFINITY, f64::max);
    let length = high - low;
    (length.is_finite() && length > 0.0).then_some(length)
}

/// The outline of a model by the preset of its object and its path, see `NavesApp::footprint`.
type Footprints<'a> = &'a dyn Fn(Option<&str>, &str) -> Option<Vec<(f64, f64)>>;

/// The dashed outline of every generated object an edit took away, where the edit pinned it: what was taken away stays
/// visible after the build stops generating that object, because the edit keeps its place and its model. Everything the
/// build places stands at scale 1, which is all the edit's pin needs. A building whose parts the build still placed is
/// not among them: `built_shapes` draws every part of it, and the edit of it pins slot 0 alone.
fn removed_shapes(
    session: &EditSession,
    edits: &ObjectEdits,
    selected: Option<&ObjectId>,
    footprint: Footprints<'_>,
    trees: bool,
    placed: &BTreeSet<BuildingId>,
) -> Vec<OverlayShape> {
    let mut shapes = Vec::new();
    for edit in edits
        .objects
        .iter()
        .filter(|edit| matches!(edit.edit, ObjectAction::Deleted))
        // a tree or rock that was taken away is outlined while the trees are shown
        .filter(|edit| trees || !is_mark(&edit.object.preset))
        .filter(|edit| BuildingId::named(&edit.object).is_none_or(|id| !placed.contains(&id)))
    {
        let Ok((x, y)) = session
            .source
            .frame
            .to_map(edit.generated_at.0, edit.generated_at.1)
        else {
            continue;
        };
        let at = WorldPoint { x, y };
        let is_selected = selected == Some(&edit.object);
        let points = place::outline_of(
            footprint(Some(&edit.object.preset), &edit.generated_model),
            at,
            edit.generated_yaw_deg,
            1.0,
        )
        .unwrap_or_default();
        shapes.push(OverlayShape::Outline {
            points,
            at,
            selected: is_selected,
            removed: true,
        });
        if is_selected {
            shapes.push(OverlayShape::Handle(at));
        }
    }
    shapes
}

/// The bridge replacement of `span`: among the entries of `objects` that share a way with the span, the one whose
/// middle is nearest to the span's, within [`BRIDGE_MATCH_M`]; with none of those, the nearest of all within the same
/// distance. The build matches an entry to its span the same way.
#[must_use]
fn replacement_of<'a>(
    objects: &'a ObjectEdits,
    frame: &MapGeo,
    span: &BuiltSpan,
) -> Option<&'a BridgeReplacement> {
    let nearest = |shared_only: bool| {
        objects
            .bridges
            .iter()
            .filter(|bridge| {
                !shared_only
                    || bridge
                        .ways
                        .iter()
                        .any(|way| way.raw().is_some_and(|raw| span.ways.contains(&raw)))
            })
            .filter_map(|bridge| {
                let (x, y) = frame.to_map(bridge.at.0, bridge.at.1).ok()?;
                let distance = (x - span.at.0).hypot(y - span.at.1);
                (distance <= BRIDGE_MATCH_M).then_some((distance, bridge))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
    };
    nearest(true).or_else(|| nearest(false)).map(|(_, b)| b)
}

/// Where an edit of `object` is pinned: the model the build placed it with, and where and how it stood. An earlier
/// edit's pin is kept, because the build's object of a replaced piece carries the replacement model.
fn pinned(session: &EditSession, object: &GeneratedObject) -> Option<(String, (f64, f64), f64)> {
    if let Some(edit) = session
        .source
        .objects
        .objects
        .iter()
        .find(|edit| edit.object == object.id)
    {
        return Some((
            edit.generated_model.clone(),
            edit.generated_at,
            edit.generated_yaw_deg,
        ));
    }
    let (lat, lon) = session.source.frame.to_geo(object.x, object.y).ok()?;
    Some((object.model.clone(), (lat, lon), object.yaw.to_degrees()))
}

/// Move: press on the selected generated object, drag and release where it should stand. `true` when the event was for
/// the object, so that a level's own Move does not also see it. On the map only.
pub fn move_event(app: &mut NavesApp, event: &ViewEvent) -> bool {
    if app.is_in_3d() {
        return false; // the gizmo's (see `gizmo_tool`)
    }
    match *event {
        ViewEvent::Press { at, ref on, .. } => {
            let object = app.selected_built().and_then(|id| app.built_object(&id));
            let Some(object) = object else {
                return false;
            };
            let under_pointer =
                matches!(&on.hit, Hit::Object(ObjectKey::Built(id)) if *whole_of(id) == object.id);
            if !under_pointer && !app.on_the_built(&object, at) {
                return false;
            }
            if app.is_replaced(&object.id) {
                return true; // the status line says why
            }
            app.built_drag = Some(Drag {
                edit: app.object_edit(&object.id),
                origin: WorldPoint {
                    x: object.x,
                    y: object.y,
                },
                from: at,
                yaw_deg: object.yaw.to_degrees(),
                object,
            });
            true
        }
        ViewEvent::Drag { .. } => app.built_drag.is_some(),
        ViewEvent::Release { at, .. } => match app.built_drag.take() {
            Some(drag) => {
                moved(app, &drag, at);
                true
            }
            None => false,
        },
        _ => false,
    }
}

/// Puts the object where the drag let go: by as much as the pointer moved, one edit. An edit that somebody else made of it
/// during the drag stays.
fn moved(app: &mut NavesApp, drag: &Drag, to: WorldPoint) {
    let (dx, dy) = (to.x - drag.from.x, to.y - drag.from.y);
    if dx.hypot(dy) < place::MOVED_M {
        return; // not moved
    }
    if app.object_edit(&drag.object.id) != drag.edit {
        return;
    }
    let to = WorldPoint {
        x: drag.origin.x + dx,
        y: drag.origin.y + dy,
    };
    if let Some(action) = app.moved_built(&drag.object, to, drag.yaw_deg) {
        app.edit_built(&drag.object, action).ok(); // an error is a problem already
    }
}

/// The buildings the build placed a part of.
fn placed_buildings(generated: &Generated) -> BTreeSet<BuildingId> {
    all_objects(generated)
        .filter_map(|object| object.id.as_ref())
        .filter_map(BuildingId::named)
        .collect()
}

impl NavesApp {
    /// The outline of each generated object that was edited or is selected, with the ticks an edited way carries at its
    /// ends, and with a dashed quiet outline for the parts of a building that an edit took away: the build knows every
    /// part of it, where the edit pins slot 0 alone.
    fn placed_outlines(
        &self,
        generated: &Generated,
        edits: &ObjectEdits,
        selected_built: Option<&ObjectId>,
        dragged: Option<&PlacedObject>,
    ) -> Vec<OverlayShape> {
        let mut shapes = Vec::new();
        for object in all_objects(generated) {
            let Some(id) = object.id.as_ref() else {
                continue;
            };
            // a palace is one building of several parts: an edit and the selection are those of its slot 0, and every
            // part of it is outlined
            let whole = whole_of(id);
            let edit = edits.objects.iter().find(|edit| edit.object == *whole);
            let selected = selected_built == Some(&*whole);
            if edit.is_none() && !selected {
                continue;
            }
            let removed = matches!(edit.map(|edit| &edit.edit), Some(ObjectAction::Deleted));
            // what an edit took away stays visible where the edit pinned it, which the one entry of a building does not
            // give for its other parts: those are drawn here, as the build placed them
            if removed && BuildingId::named(id).is_none() {
                continue;
            }
            let object = dragged.filter(|d| d.id == object.id).unwrap_or(object);
            let at = WorldPoint {
                x: object.x,
                y: object.y,
            };
            let yaw_deg = object.yaw.to_degrees();
            let unit = object.scale;
            let points = place::outline_of(
                self.footprint(Some(&id.preset), &object.model),
                at,
                yaw_deg,
                unit,
            )
            .unwrap_or_default();
            shapes.push(OverlayShape::Outline {
                points,
                at,
                selected,
                removed,
            });
            if selected {
                shapes.push(OverlayShape::Handle(at));
            }
            if removed {
                continue; // no ports on what is gone
            }
            // the ticks mark the ports of a piece that lies around the point, which the box of another model does not
            // give
            let outline = self
                .catalog
                .as_deref()
                .filter(|c| has_own_origin(Some(c), Some(&id.preset), &object.model))
                .and_then(|c| c.footprint(&object.model));
            let length = model_length(outline).map(|l| l * unit);
            shapes.extend(end_marks(at, yaw_deg, length));
        }
        shapes
    }

    /// The generated objects of the last build: the pieces, junctions and bridge parts it placed. Empty while the
    /// roads are not built. The trees and rocks are not among them (see [`NavesApp::marked`]).
    #[must_use]
    pub(in crate::gui) fn built_objects(&self) -> Vec<GeneratedObject> {
        let Some(generated) = self.generated_roads() else {
            return Vec::new();
        };
        all_objects(&generated).filter_map(generated_of).collect()
    }

    /// The generated object `id`: one of [`NavesApp::built_objects`], or a tree or rock.
    #[must_use]
    pub(in crate::gui) fn built_object(&self, id: &ObjectId) -> Option<GeneratedObject> {
        if is_mark(&id.preset) {
            return self.marked(id).as_ref().and_then(generated_of);
        }
        self.built_objects().into_iter().find(|o| &o.id == id)
    }

    /// Whether `at` is on the generated object `object` or, for a building, on any part of it: a palace is one building
    /// of several objects, and a press on any of them is a press on the whole of it.
    #[must_use]
    fn on_the_built(&self, object: &GeneratedObject, at: WorldPoint) -> bool {
        let on = |part: &GeneratedObject| {
            self.piece_hit(
                &part.model,
                WorldPoint {
                    x: part.x,
                    y: part.y,
                },
                part.yaw.to_degrees(),
                part.scale,
                at,
            )
        };
        if BuildingId::named(&object.id).is_none() {
            return on(object);
        }
        let whole = whole_of(&object.id);
        self.built_objects()
            .iter()
            .filter(|part| *whole_of(&part.id) == *whole)
            .any(on)
    }

    /// Whether another model is in the place of the generated object `id`. It is neither moved nor turned: there is one edit
    /// of an object, and a move would take the place of the replacement.
    pub(super) fn is_replaced(&self, id: &ObjectId) -> bool {
        let edit = self.object_edit(id).map(|edit| edit.edit);
        matches!(edit, Some(ObjectAction::Replaced { .. }))
    }

    /// The edit that puts `object`, which is turned to `yaw_deg` in the last build, at `to`. The turn of a move there is
    /// stays: the last build may be from before it. A pole keeps that of any edit, because it goes on facing its lines and
    /// has a heading in the build that nobody gave it.
    pub(super) fn moved_built(
        &mut self,
        object: &GeneratedObject,
        to: WorldPoint,
        yaw_deg: f64,
    ) -> Option<ObjectAction> {
        let at = self.geo_of(to)?;
        let session = self.edit.session()?;
        let edits = &session.source.objects;
        let edit = edits.objects.iter().find(|edit| edit.object == object.id);
        let was_moved = edit.is_some_and(|edit| matches!(edit.edit, ObjectAction::Moved { .. }));
        let is_a_pole = object.id.preset == POWER_PRESET;
        let kept = (was_moved || is_a_pole).then(|| edits.kept_yaw_deg(&object.id));
        Some(ObjectAction::Moved {
            at,
            yaw_deg: kept.flatten().unwrap_or(yaw_deg),
        })
    }

    /// The edit that turns `object` to `yaw_deg` where it is: where an edit there is puts it, else where the build did.
    pub(super) fn turned_built(
        &mut self,
        object: &GeneratedObject,
        yaw_deg: f64,
    ) -> Option<ObjectAction> {
        let at = match self.object_edit(&object.id).map(|edit| edit.edit) {
            Some(ObjectAction::Moved { at, .. }) => at,
            _ => self.geo_of(WorldPoint {
                x: object.x,
                y: object.y,
            })?,
        };
        Some(ObjectAction::Moved { at, yaw_deg })
    }

    /// The latitude and longitude of `at`; a place that has none is a problem of the edit.
    fn geo_of(&mut self, at: WorldPoint) -> Option<(f64, f64)> {
        match self.edit.session()?.source.frame.to_geo(at.x, at.y) {
            Ok(at) => Some(at),
            Err(error) => {
                self.set_edit_problem(format!("The edit cannot be made: {error}"));
                None
            }
        }
    }

    /// The generated object that is selected, when one is.
    #[must_use]
    pub(in crate::gui) fn selected_built(&self) -> Option<ObjectId> {
        match self.selection.as_ref()?.target.as_ref()? {
            Target::Built(id) => Some(id.clone()),
            _ => None,
        }
    }

    /// The bridge span that is selected, when one is.
    #[must_use]
    pub(in crate::gui) fn selected_span(&self) -> Option<String> {
        match self.selection.as_ref()?.target.as_ref()? {
            Target::Span(id) => Some(id.clone()),
            _ => None,
        }
    }

    /// The edit of the generated object `object` that is in `edits/objects.toml`, if there is one.
    #[must_use]
    pub(in crate::gui) fn object_edit(&self, object: &ObjectId) -> Option<ObjectEdit> {
        let session = self.edit.session()?;
        session
            .source
            .objects
            .objects
            .iter()
            .find(|edit| &edit.object == object)
            .cloned()
    }

    /// The bridge replacement that is in `edits/objects.toml` for `span`, if there is one.
    #[must_use]
    pub(in crate::gui) fn span_replacement(&self, span: &BuiltSpan) -> Option<BridgeReplacement> {
        let session = self.edit.session()?;
        replacement_of(&session.source.objects, &session.source.frame, span).cloned()
    }

    /// The shapes of what the build made: the outline of each generated object that was edited or is selected, with
    /// the ticks an edited way carries at its ends, and a dashed quiet outline where a deleted one was — also once the
    /// build does not generate it any more, because that outline comes from the edit; the outline of each bridge span
    /// that was replaced or is selected. What nobody touched is left to the road layers.
    #[must_use]
    pub(in crate::gui) fn built_shapes(&self) -> Vec<OverlayShape> {
        let (Some(session), Some(generated)) = (self.edit.session(), self.generated_roads()) else {
            return Vec::new();
        };
        let edits = &session.source.objects;
        let selected_built = self.selected_built();
        let selected_span = self.selected_span();
        // one that the gizmo drags is drawn as it is now
        let dragged = match self.gizmo.dragged() {
            Some(Subject::Built(dragged)) => Some(&dragged.object),
            _ => None,
        };
        // only a building that an edit takes away asks whether its parts still stand: the set of all of them is built
        // for that alone
        let deleting = edits
            .objects
            .iter()
            .any(|edit| matches!(edit.edit, ObjectAction::Deleted));
        let placed = if deleting {
            placed_buildings(&generated)
        } else {
            BTreeSet::new()
        };
        let mut shapes = self.placed_outlines(&generated, edits, selected_built.as_ref(), dragged);
        shapes.extend(removed_shapes(
            session,
            edits,
            selected_built.as_ref(),
            &|preset, model| self.footprint(preset, model),
            self.tree_view().is_some(),
            &placed,
        ));
        // the selected tree or rock: the marks are drawn from the build, so it needs its own outline
        let mark = selected_built.as_ref().and_then(|id| self.marked(id));
        if let Some(tree) = mark.map(|mark| dragged.cloned().unwrap_or(mark)) {
            let at = WorldPoint {
                x: tree.x,
                y: tree.y,
            };
            shapes.push(OverlayShape::Outline {
                points: Vec::new(),
                at,
                selected: true,
                removed: false,
            });
            shapes.push(OverlayShape::Handle(at));
        }
        for span in &generated.spans {
            let selected = selected_span.as_deref() == Some(span.id.as_str());
            let replaced = replacement_of(edits, &session.source.frame, span).is_some();
            if !replaced && !selected {
                continue;
            }
            let at = WorldPoint {
                x: span.at.0,
                y: span.at.1,
            };
            shapes.push(OverlayShape::Outline {
                points: deck(span),
                at,
                selected,
                removed: false,
            });
            if selected {
                shapes.push(OverlayShape::Handle(at));
            } else {
                shapes.extend(end_marks(at, span.heading.to_degrees(), Some(span.length)));
            }
        }
        shapes
    }

    /// Stores `action` as the edit of the generated object `object`: one edit, one undo step. A failure is written to
    /// the log.
    pub(in crate::gui) fn edit_built(
        &mut self,
        object: &GeneratedObject,
        action: ObjectAction,
    ) -> Result<(), String> {
        let Some((generated_model, generated_at, generated_yaw_deg)) = self
            .edit
            .session()
            .and_then(|session| pinned(session, object))
        else {
            return Err("The edit cannot be made: the piece is not on the map".to_string());
        };
        let new = NewObjectEdit {
            object: object.id.clone(),
            generated_model,
            generated_at,
            generated_yaw_deg,
            edit: action,
            by: By::User,
        };
        self.edit_objects(|objects, _| objects.set_object_edit(new))
            .map(|_| ())
    }

    /// Applies one of the changes the properties of a generated object offer: one edit, one undo step. A change that
    /// changes nothing is not an edit.
    pub(in crate::gui) fn change_built(
        &mut self,
        object: &GeneratedObject,
        change: &BuiltChange,
    ) -> Result<(), String> {
        let edit = self.object_edit(&object.id);
        match change {
            BuiltChange::ReplaceWith(model) => {
                if object.model == *model {
                    return Ok(());
                }
                self.edit_built(
                    object,
                    ObjectAction::Replaced {
                        model: model.clone(),
                    },
                )
            }
            BuiltChange::Delete => {
                if matches!(edit.map(|edit| edit.edit), Some(ObjectAction::Deleted)) {
                    return Ok(());
                }
                self.edit_built(object, ObjectAction::Deleted)
            }
            BuiltChange::Reset => {
                if edit.is_none() {
                    return Ok(());
                }
                let id = object.id.clone();
                self.edit_objects(move |objects, _| {
                    objects.reset_object(&id);
                    Ok(())
                })
            }
        }
    }

    /// Applies one of the changes the properties of a bridge span offer: one edit, one undo step. A change that
    /// changes nothing is not an edit; without a replacement there is nothing to change but Reset.
    pub(in crate::gui) fn change_span(
        &mut self,
        span: &BuiltSpan,
        change: &SpanChange,
    ) -> Result<(), String> {
        let (existing, frame) = {
            let Some(session) = self.edit.session() else {
                return Err("The edit cannot be made: the roads are not ready".to_string());
            };
            (
                replacement_of(&session.source.objects, &session.source.frame, span).cloned(),
                session.source.frame.clone(),
            )
        };
        if *change == SpanChange::Reset {
            let Some(existing) = existing else {
                return Ok(());
            };
            return self.delete_object(existing.id);
        }
        let Some(existing) = existing else {
            return Ok(());
        };
        let at = frame
            .to_geo(span.at.0, span.at.1)
            .map_err(|error| format!("The edit cannot be made: {error}"))?;
        let mut new = NewBridge {
            at,
            ways: existing.ways.clone(),
            model: existing.model.clone(),
            yaw_deg: existing.yaw_deg,
            offset_m: existing.offset_m,
            earthwork: existing.earthwork,
            by: existing.by,
        };
        let before = (new.offset_m, new.earthwork);
        match *change {
            SpanChange::Offset(metres) => {
                new.offset_m = metres.clamp(*SPAN_OFFSET_M.start(), *SPAN_OFFSET_M.end());
            }
            SpanChange::Earthwork(earthwork) => new.earthwork = earthwork,
            SpanChange::Reset => {} // handled above
        }
        let unchanged = before.0.total_cmp(&new.offset_m).is_eq() && before.1 == new.earthwork;
        if unchanged {
            return Ok(());
        }
        self.edit_objects(|objects, _| objects.set_bridge(new))
            .map(|_| ())
    }

    /// Replaces the selected bridge span by the bridge model `model`, if a span is selected and `model` is one of the
    /// catalogue's bridges: one edit, one undo step (spec 5.6). A replacement that is already there keeps its height
    /// offset and earthwork. `true` when it did.
    pub(in crate::gui) fn replace_selected_span(&mut self, model: &str) -> bool {
        let Some(id) = self.selected_span() else {
            return false;
        };
        let is_bridge = self
            .catalog
            .as_deref()
            .is_some_and(|catalog| catalog.bridges().iter().any(|bridge| bridge.model == model));
        if !is_bridge {
            return false;
        }
        let Some(generated) = self.generated_roads() else {
            return false;
        };
        let Some(span) = generated.spans.iter().find(|span| span.id == id).cloned() else {
            return false;
        };
        let ways: Vec<ElementId> = span
            .ways
            .iter()
            .filter_map(|&raw| ElementId::from_raw(raw))
            .collect();
        if ways.is_empty() {
            return false; // a span whose ways cannot be named cannot be replaced
        }
        let (existing, frame) = {
            let Some(session) = self.edit.session() else {
                return false;
            };
            (
                replacement_of(&session.source.objects, &session.source.frame, &span).cloned(),
                session.source.frame.clone(),
            )
        };
        let Ok(at) = frame.to_geo(span.at.0, span.at.1) else {
            self.set_edit_problem("The edit cannot be made: the span is off the map".to_string());
            return false;
        };
        let new = NewBridge {
            at,
            ways,
            model: model.to_string(),
            yaw_deg: existing.as_ref().and_then(|bridge| bridge.yaw_deg),
            offset_m: existing.as_ref().map_or(0.0, |bridge| bridge.offset_m),
            earthwork: existing
                .as_ref()
                .map_or_else(Earthwork::default, |bridge| bridge.earthwork),
            by: By::User,
        };
        self.edit_objects(|objects, _| objects.set_bridge(new))
            .is_ok()
    }

    /// The status line while a bridge span is selected: the model that is picked in the list replaces it.
    #[must_use]
    pub(in crate::gui) fn span_status(&self) -> Option<&'static str> {
        self.selected_span().map(|_| SPAN_STATUS)
    }
}
