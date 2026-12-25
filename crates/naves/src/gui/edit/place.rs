// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The models placed on the ground: Place, Rotate, Scale and Move on the map, Duplicate and Delete, the footprint the
//! overlay draws for each of them and the properties of one. Every gesture is one edit, so one undo step.
//!
//! A model is drawn as the footprint of the game's catalogue (the plan outline the item list draws), turned the way
//! the build turns it, with a short tick towards its heading; a model the catalogue has no size for is a small square
//! at its origin.

use naves_core::forestry::models::forest_model;
use std::borrow::Cow;
use std::ops::RangeInclusive;

use eframe::egui::{self, RichText};
use naves_core::edits::objects::MODEL_SCALE;
use naves_core::edits::{By, Earthwork, HeightMode, NewModel, PlacedModel};
use naves_core::heightmap::MapGeo;
use naves_core::projection::ProjectionError;
use naves_render::{Hit, ObjectKey};

use super::EditSession;
use super::gizmo_tool::{Subject, leaning_of};
use super::hit::Target;
use super::overlay::OverlayShape;
use super::properties::{Number, gesture_value};
use crate::gui::NavesApp;
use crate::gui::levels::Level;
use crate::gui::levels::roads::model_name;
use crate::gui::selection::Selection;
use crate::gui::shortcuts::ToolId;
use crate::gui::theme::{checkbox, tokens};
use crate::gui::viewport::stand_ins::{GHOST_ID, is_laid_on_the_ground, is_on_the_map};
use crate::gui::viewport::{Footing, Pointed, ViewEvent, ViewKind, WorldPoint};

/// The prefix of the id of a model in the item list.
const MODEL_ITEM: &str = "model.";
/// How far east Ctrl+G puts the copy of a model, in map metres.
pub const DUPLICATE_OFFSET_M: f64 = 5.0;
/// How far Alt+wheel turns the model that is about to be placed, in degrees.
pub const TURN_DEG: f64 = 15.0;
/// The same with Shift held, for a fine turn.
pub const TURN_FINE_DEG: f64 = 1.0;
/// What a turn snaps to when the drag lets go, in degrees.
pub const SNAP_DEG: f64 = 1.0;
/// The shortest arm a Scale drag measures from, in map metres: a press on the origin would divide by zero.
const SCALE_ARM_M: f64 = 0.5;
/// A drag shorter than this, in map metres, moves nothing.
pub(super) const MOVED_M: f64 = 0.01;
/// How far above or under the ground a model can stand, in real metres.
pub(super) const OFFSET_M: RangeInclusive<f64> = -100.0..=100.0;
/// How far a model can be pitched and rolled, in degrees.
const TILT_DEG: RangeInclusive<f64> = -180.0..=180.0;
/// The choices of the height of a placed model, and the row of the metres above the ground.
const ON_THE_GROUND: &str = "On the ground";
const ABOVE_THE_GROUND: &str = "Above the ground";
const ABOVE_THE_GROUND_BY: &str = "Above the ground by";
/// A top that is nearer to the ground than this is the ground. In map metres, as the view has them: it is about how exactly
/// the two are known there, not about a height that somebody asked for.
const NO_TOP_MAP_M: f64 = 0.05;
/// Why nothing can be placed where the pointer is.
const OFF_THE_MAP: &str =
    "Place: this is beyond the edge of the map, where the build places nothing.";
const NO_GROUND: &str =
    "Place: there is no ground here; point at the ground or at the top of something.";
const TOO_HIGH: &str =
    "Place: this is more than 100 m above or below the ground, further than a model can stand.";
const NO_HEIGHTS: &str =
    "Place: the height scale of the project is 0, so a model cannot stand on anything.";

/// Where a model put down now would stand.
#[derive(Debug, Clone, Copy)]
struct Spot {
    at: WorldPoint,
    height: HeightMode,
    /// The pointer is on the top of something, and the model is one that lies on the ground all the same.
    below: bool,
}

/// What a drag of a placed model does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gesture {
    /// Turn it around its origin.
    Rotate,
    /// Grow or shrink it.
    Scale,
    /// Put it down where it is let go.
    Move,
}

/// A placed model being turned, scaled or moved: what the press found, until the release saves it.
#[derive(Debug, Clone, Copy)]
pub struct Drag {
    /// The model.
    pub id: u64,
    /// What the gesture does.
    pub gesture: Gesture,
    /// Where it stands, in map metres.
    pub origin: WorldPoint,
    /// Where the pointer went down.
    pub from: WorldPoint,
}

/// The footprint of `model` in map metres: the catalogue's outline (in the model's game metres, centred on its origin,
/// its length along the local x axis) turned by `yaw_deg` the way the build turns it, times `unit` — the model's own
/// scale, because a game metre is a map metre. `None` when the catalogue does not know the model's size.
#[must_use]
pub(in crate::gui) fn outline_of(
    footprint: Option<Vec<(f64, f64)>>,
    origin: WorldPoint,
    yaw_deg: f64,
    unit: f64,
) -> Option<Vec<WorldPoint>> {
    let outline = footprint?;
    let (sin, cos) = yaw_deg.to_radians().sin_cos();
    Some(
        outline
            .iter()
            .map(|&(x, y)| WorldPoint {
                x: origin.x + unit * (x * sin + y * cos),
                y: origin.y + unit * (x * cos - y * sin),
            })
            .collect(),
    )
}

/// `deg` in `0..360`, the way the edit files store a turn.
pub(super) fn wrap_yaw(deg: f64) -> f64 {
    let turned = deg.rem_euclid(360.0);
    if turned >= 360.0 { 0.0 } else { turned }
}

/// The yaw a model of the yaw `yaw_deg` has when it is dragged round by `turned` degrees counter-clockwise: it snaps to
/// [`SNAP_DEG`].
pub(super) fn turned_yaw(yaw_deg: f64, turned: f64) -> f64 {
    wrap_yaw(((yaw_deg - turned) / SNAP_DEG).round() * SNAP_DEG)
}

/// The angle of `at` around `origin`, in degrees counter-clockwise from east.
fn angle_deg(origin: WorldPoint, at: WorldPoint) -> f64 {
    (at.y - origin.y).atan2(at.x - origin.x).to_degrees()
}

/// The distance from `origin` to `at`, never shorter than [`SCALE_ARM_M`].
fn arm(origin: WorldPoint, at: WorldPoint) -> f64 {
    (at.x - origin.x).hypot(at.y - origin.y).max(SCALE_ARM_M)
}

/// The model as a [`NewModel`], to store a changed copy of it.
fn to_new(model: &PlacedModel) -> NewModel {
    NewModel {
        model: model.model.clone(),
        at: model.at,
        yaw_deg: model.yaw_deg,
        pitch_deg: model.pitch_deg,
        roll_deg: model.roll_deg,
        scale: model.scale,
        height: model.height,
        earthwork: model.earthwork,
        by: model.by,
    }
}

/// The placed model `id`, while it is there.
pub(super) fn placed_model(app: &NavesApp, id: u64) -> Option<PlacedModel> {
    let models = &app.edit.session()?.source.objects.models;
    models.iter().find(|model| model.id == id).cloned()
}

/// `model` put `east` and `north` map metres from where it stands; as it is for less than [`MOVED_M`].
pub(super) fn moved_by(
    frame: &MapGeo,
    model: &PlacedModel,
    (east, north): (f64, f64),
) -> Result<PlacedModel, ProjectionError> {
    if east.hypot(north) < MOVED_M {
        return Ok(model.clone());
    }
    let (x, y) = frame.to_map(model.at.0, model.at.1)?;
    let at = frame.to_geo(x + east, y + north)?;
    Ok(PlacedModel {
        at,
        ..model.clone()
    })
}

/// `model` grown to `ratio` times its size, within the limits of a model.
pub(super) fn scaled(model: &PlacedModel, ratio: f64) -> PlacedModel {
    PlacedModel {
        scale: (model.scale * ratio).clamp(*MODEL_SCALE.start(), *MODEL_SCALE.end()),
        ..model.clone()
    }
}

/// `model` at the height `height`.
pub(super) fn with_height(model: &PlacedModel, height: HeightMode) -> PlacedModel {
    PlacedModel {
        height,
        ..model.clone()
    }
}

/// The metres a model stands above the ground; 0 for one on it.
pub(super) fn offset_of(height: HeightMode) -> f64 {
    match height {
        HeightMode::Offset(metres) => metres,
        HeightMode::Ground => 0.0,
    }
}

/// A change of one property of a placed model. Each is one edit, so one undo step.
#[derive(Debug, Clone, PartialEq)]
pub enum ModelChange {
    /// The turn, in degrees clockwise from north.
    Yaw(f64),
    /// How far the nose is up, in degrees.
    Pitch(f64),
    /// How far the right side is down, in degrees.
    Roll(f64),
    /// The uniform scale of the model.
    Scale(f64),
    /// How high it stands.
    Height(HeightMode),
    /// Whether the ground is shaped to it.
    Earthwork(Earthwork),
    /// Takes the model and the shapes attached to it away.
    Delete,
}

/// The model `model` with `change` made; `None` for a change that does not apply.
fn changed(model: &PlacedModel, change: &ModelChange) -> Option<NewModel> {
    let mut new = to_new(model);
    match *change {
        ModelChange::Yaw(yaw) => new.yaw_deg = wrap_yaw(yaw),
        ModelChange::Pitch(pitch) => {
            new.pitch_deg = pitch.clamp(*TILT_DEG.start(), *TILT_DEG.end());
        }
        ModelChange::Roll(roll) => new.roll_deg = roll.clamp(*TILT_DEG.start(), *TILT_DEG.end()),
        ModelChange::Scale(scale) => {
            new.scale = scale.clamp(*MODEL_SCALE.start(), *MODEL_SCALE.end());
        }
        ModelChange::Height(height) => new.height = height,
        ModelChange::Earthwork(earthwork) => new.earthwork = Some(earthwork),
        ModelChange::Delete => return None,
    }
    Some(new)
}

/// What a click on the placed model `id` of `session` selects.
fn selection_of(session: &EditSession, id: u64) -> Option<Selection> {
    let model = session
        .source
        .objects
        .models
        .iter()
        .find(|model| model.id == id)?;
    let (x, y) = session.source.frame.to_map(model.at.0, model.at.1).ok()?;
    Some(Selection {
        level: Level::Objects,
        title: model_name(&model.model),
        rows: Vec::new(),
        origin: None,
        at: WorldPoint { x, y },
        span_m: None,
        target: Some(Target::Model(id)),
    })
}

/// What a click on the placed model `id` selects, once the map is read.
#[must_use]
pub fn selection(app: &NavesApp, id: u64) -> Option<Selection> {
    selection_of(app.edit.session()?, id)
}

/// The placed model a click at `at` picks: the nearest whose footprint — or, for a model the catalogue has no size
/// for, whose origin — is under the pointer.
#[must_use]
pub fn pick(app: &NavesApp, at: WorldPoint) -> Option<Selection> {
    let session = app.edit.session()?;
    let mut found: Option<(u64, f64)> = None;
    for model in &session.source.objects.models {
        let Some(origin) = app.model_origin(model) else {
            continue;
        };
        if !app.model_hit(model, origin, at) {
            continue;
        }
        let distance = (at.x - origin.x).hypot(at.y - origin.y);
        if found.is_none_or(|(_, best)| distance <= best) {
            found = Some((model.id, distance));
        }
    }
    let (id, _) = found?;
    selection(app, id)
}

/// Place: a click puts the picked model down at the pointer, turned by [`NavesApp::place_yaw`], and stays in Place.
/// In the 3D view it stands where it hung: on the ground or on the top of what is pointed at (see [`Footing`]).
pub fn place_event(app: &mut NavesApp, event: &ViewEvent) {
    let ViewEvent::Click { at, ref on, .. } = *event else {
        return;
    };
    let Some(model) = app.picked_model().map(str::to_owned) else {
        app.notice = Some("Place: pick a model in the list, then click on the map.");
        return;
    };
    match app.spot(&model, at, on) {
        Ok(spot) => place(app, &model, spot),
        Err(why) => app.notice = Some(why),
    }
}

fn place(app: &mut NavesApp, model: &str, spot: Spot) {
    let new = match app.new_model(model, spot) {
        Some(Ok(new)) => new,
        Some(Err(error)) => {
            app.set_edit_problem(format!("The edit cannot be made: {error}"));
            return;
        }
        None => return,
    };
    if let Ok(id) = app.edit_objects(|objects, _| objects.add_model(new)) {
        app.select_model(id);
    }
}

/// Rotate: press on the selected model, drag around its origin, release; the turn snaps to [`SNAP_DEG`].
pub fn rotate_event(app: &mut NavesApp, event: &ViewEvent) {
    drag_event(app, event, Gesture::Rotate);
}

/// Scale: drag away from the model to grow it, towards it to shrink; the model's limits stop it.
pub fn scale_event(app: &mut NavesApp, event: &ViewEvent) {
    drag_event(app, event, Gesture::Scale);
}

/// Move: press on the selected model, drag, release where it should stand. `true` when the event was for the model, so
/// that the level's own Move does not also see it.
pub fn move_event(app: &mut NavesApp, event: &ViewEvent) -> bool {
    app.tool == ToolId::MOVE && drag_event(app, event, Gesture::Move)
}

/// The press, drag and release of one gesture of a model on the map; `true` while one is in progress or ends here. In
/// the 3D view the gizmo does this (see [`super::gizmo_tool`]).
fn drag_event(app: &mut NavesApp, event: &ViewEvent, gesture: Gesture) -> bool {
    if app.is_in_3d() {
        return false;
    }
    match *event {
        ViewEvent::Press { at, ref on, .. } => {
            let selected = app.selected_model();
            let Some(model) = selected.and_then(|id| placed_model(app, id)) else {
                return false;
            };
            let Some(origin) = app.model_origin(&model) else {
                return false;
            };
            let under_pointer = on.hit == Hit::Object(ObjectKey::Placed(model.id));
            if !under_pointer && !app.model_hit(&model, origin, at) {
                return false;
            }
            app.model_drag = Some(Drag {
                id: model.id,
                gesture,
                origin,
                from: at,
            });
            true
        }
        ViewEvent::Drag { .. } => app.model_drag.is_some(),
        ViewEvent::Release { at, .. } => match app.model_drag.take() {
            Some(drag) => {
                finish(app, &drag, at);
                true
            }
            None => false,
        },
        _ => false,
    }
}

/// The one edit the drag makes when it lets go at `to`.
fn finish(app: &mut NavesApp, drag: &Drag, to: WorldPoint) {
    let Some(model) = placed_model(app, drag.id) else {
        return;
    };
    let new = match drag.gesture {
        Gesture::Rotate => {
            let turned = angle_deg(drag.origin, to) - angle_deg(drag.origin, drag.from);
            PlacedModel {
                yaw_deg: turned_yaw(model.yaw_deg, turned),
                ..model
            }
        }
        Gesture::Scale => scaled(&model, arm(drag.origin, to) / arm(drag.origin, drag.from)),
        Gesture::Move => {
            let by = (to.x - drag.from.x, to.y - drag.from.y);
            let moved = app
                .edit
                .session()
                .map(|session| moved_by(&session.source.frame, &model, by));
            match moved {
                Some(Ok(moved)) => moved,
                Some(Err(error)) => {
                    app.set_edit_problem(format!("The edit cannot be made: {error}"));
                    return;
                }
                None => return,
            }
        }
    };
    app.replace_model(&new).ok(); // an error is a problem already
}

/// The properties of the placed model `model`: its name, the model path in the quiet ink, the turn, the scale, how
/// high it stands, the switch that shapes the ground to it, and Delete. `is_road_part` says whether its kind has the
/// earthwork on while the file says nothing (a road piece does), `can_fit` whether the build can shape the ground to
/// it at all, `can_tilt` whether it can be pitched and rolled (a house or a road piece cannot). Every widget's label
/// is its accessible name. Returns the change the person made, if any.
pub fn model_properties(
    ui: &mut egui::Ui,
    model: &PlacedModel,
    name: &str,
    is_road_part: bool,
    can_fit: bool,
    can_tilt: bool,
) -> Option<ModelChange> {
    ui.label(RichText::new(name).strong());
    ui.label(RichText::new(&model.model).small().color(tokens::INK_QUIET));
    ui.add_space(6.0);
    let mut change = property_rows(ui, model, can_tilt);
    let mut fit = model.earthwork.unwrap_or(if is_road_part {
        Earthwork::Fit
    } else {
        Earthwork::None
    }) == Earthwork::Fit;
    // one that the file has on can still be switched off
    let switch = ui
        .add_enabled_ui(can_fit || fit, |ui| {
            checkbox(ui, &mut fit, "Shape the ground to fit").on_hover_text(
                "Off: the model stands on the ground as it is, and the build shapes nothing for it.",
            )
        })
        .inner;
    if !can_fit {
        let why = "Only road, rail and bridge parts have the ground shaped to them.";
        ui.add(egui::Label::new(RichText::new(why).small().color(tokens::INK_QUIET)).wrap());
    }
    if switch.changed() {
        change = Some(ModelChange::Earthwork(if fit {
            Earthwork::Fit
        } else {
            Earthwork::None
        }));
    }
    ui.add_space(6.0);
    if ui.button("Delete").clicked() {
        change = Some(ModelChange::Delete);
    }
    change
}

/// A row of the properties grid for one of the two angles a model is tilted by; the new one, once it is changed.
fn tilt_row(
    ui: &mut egui::Ui,
    model: u64,
    (label, field): (&str, &'static str),
    degrees: f64,
) -> Option<f64> {
    let label = ui.label(label);
    let number = Number {
        range: TILT_DEG,
        speed: 0.5,
        suffix: "°",
    };
    let new = gesture_value(ui, model, field, &label, degrees, number);
    ui.end_row();
    new
}

/// The rows of the properties grid: the turns, the scale and the height, under the name and over the path of the model.
fn property_rows(ui: &mut egui::Ui, model: &PlacedModel, can_tilt: bool) -> Option<ModelChange> {
    let mut change = None;
    egui::Grid::new(("model-properties", model.id))
        .num_columns(2)
        .spacing([10.0, 4.0])
        .show(ui, |ui| {
            let label = ui.label("Yaw");
            if let Some(yaw) = gesture_value(
                ui,
                model.id,
                "yaw",
                &label,
                model.yaw_deg,
                Number {
                    range: 0.0..=360.0,
                    speed: 0.5,
                    suffix: "°",
                },
            ) {
                change = Some(ModelChange::Yaw(yaw));
            }
            ui.end_row();

            if can_tilt {
                if let Some(v) = tilt_row(ui, model.id, ("Pitch", "pitch"), model.pitch_deg) {
                    change = Some(ModelChange::Pitch(v));
                }
                if let Some(v) = tilt_row(ui, model.id, ("Roll", "roll"), model.roll_deg) {
                    change = Some(ModelChange::Roll(v));
                }
            }

            let label = ui.label("Scale");
            let scale = gesture_value(
                ui,
                model.id,
                "scale",
                &label,
                model.scale,
                Number {
                    range: MODEL_SCALE,
                    speed: 0.01,
                    suffix: "",
                },
            );
            if let Some(scale) = scale {
                change = Some(ModelChange::Scale(scale));
            }
            ui.end_row();

            let label = ui.label("Height");
            let above = matches!(model.height, HeightMode::Offset(_));
            let combo = egui::ComboBox::from_id_salt(("model-height", model.id))
                .selected_text(if above {
                    ABOVE_THE_GROUND
                } else {
                    ON_THE_GROUND
                })
                .show_ui(ui, |ui| {
                    if ui.selectable_label(!above, ON_THE_GROUND).clicked() {
                        change = Some(ModelChange::Height(HeightMode::Ground));
                    }
                    if ui.selectable_label(above, ABOVE_THE_GROUND).clicked() {
                        change = Some(ModelChange::Height(HeightMode::Offset(offset_of(
                            model.height,
                        ))));
                    }
                });
            combo.response.labelled_by(label.id);
            ui.end_row();

            if let HeightMode::Offset(metres) = model.height {
                let label = ui.label(ABOVE_THE_GROUND_BY);
                if let Some(metres) = gesture_value(
                    ui,
                    model.id,
                    "offset",
                    &label,
                    metres,
                    Number {
                        range: OFFSET_M,
                        speed: 0.05,
                        suffix: " m",
                    },
                ) {
                    change = Some(ModelChange::Height(HeightMode::Offset(metres)));
                }
                ui.end_row();
            }
        });
    change
}

impl NavesApp {
    /// The model of the picked item, when the item is one.
    #[must_use]
    pub(in crate::gui) fn picked_model(&self) -> Option<&str> {
        self.item.as_deref()?.strip_prefix(MODEL_ITEM)
    }

    /// The placed model that is selected, when one is.
    #[must_use]
    pub(in crate::gui) fn selected_model(&self) -> Option<u64> {
        match self.selection.as_ref()?.target.as_ref()? {
            Target::Model(id) => Some(*id),
            _ => None,
        }
    }

    /// Where the placed model `model` stands, in map metres.
    #[must_use]
    pub(in crate::gui) fn model_origin(&self, model: &PlacedModel) -> Option<WorldPoint> {
        let session = self.edit.session()?;
        let (x, y) = session.source.frame.to_map(model.at.0, model.at.1).ok()?;
        Some(WorldPoint { x, y })
    }

    /// Whether `at` hits the model `model`, which stands at `origin`: inside its footprint, or within the hit
    /// tolerance of its origin. A model the catalogue has no size for is only hit at its origin.
    #[must_use]
    pub(in crate::gui) fn model_hit(
        &self,
        model: &PlacedModel,
        origin: WorldPoint,
        at: WorldPoint,
    ) -> bool {
        let unit = model.scale;
        self.piece_hit(&model.model, origin, model.yaw_deg, unit, at)
    }

    /// Whether `at` hits a piece of `model` that stands at `origin`, turned by `yaw_deg` and `unit` map metres per
    /// model metre: inside its footprint, or within the hit tolerance of its origin. A model the catalogue has no
    /// size for is only hit at its origin.
    #[must_use]
    pub(in crate::gui) fn piece_hit(
        &self,
        model: &str,
        origin: WorldPoint,
        yaw_deg: f64,
        unit: f64,
        at: WorldPoint,
    ) -> bool {
        if (at.x - origin.x).hypot(at.y - origin.y) <= self.hit_tolerance_m() {
            return true;
        }
        // without a catalogue a forest object has the box the build takes (along the model: z, across: x)
        let footprint = self.footprint(None, model).or_else(|| {
            forest_model(model).map(|m| {
                let corners = m.shape.outline((0.0, 0.0), 0.0, 1.0);
                corners.iter().map(|&(x, z)| (z, x)).collect()
            })
        });
        outline_of(footprint, origin, yaw_deg, unit)
            .is_some_and(|points| points.len() >= 3 && super::shapes::inside(at, &points))
    }

    /// Selects the placed model `id`, as a click on it would.
    pub(super) fn select_model(&mut self, id: u64) {
        let selected = self
            .edit
            .session()
            .and_then(|session| selection_of(session, id));
        if selected.is_some() {
            self.selection = selected;
        }
    }

    /// Where `model` put down now would stand: `at` is the ground point of the view and `on` what is under the pointer.
    /// Why it cannot stand there, otherwise.
    fn spot(&self, model: &str, at: WorldPoint, on: &Pointed) -> Result<Spot, &'static str> {
        let at = match on.footing {
            Footing::Nowhere => return Err(NO_GROUND),
            Footing::Behind => at,
            Footing::Here | Footing::Top(_) => on.at,
        };
        let map_size_m = self.edit.session().map(|s| s.source.map_size_m);
        if map_size_m.is_some_and(|size| !is_on_the_map(size, at.x, at.y)) {
            return Err(OFF_THE_MAP);
        }
        let ground = Spot {
            at,
            height: HeightMode::Ground,
            below: false,
        };
        match (on.footing, on.z) {
            (Footing::Top(under), Some(z)) => {
                let above = z - under;
                if above.abs() < NO_TOP_MAP_M {
                    return Ok(ground);
                }
                // a road piece has no height of its own: it would lie under the deck and say it stands on it
                if is_laid_on_the_ground(self.catalog.as_deref(), model) {
                    return Ok(Spot {
                        below: true,
                        ..ground
                    });
                }
                let scale = self.form.project.scale.height;
                if scale.abs() <= f64::EPSILON {
                    return Err(NO_HEIGHTS);
                }
                // real metres, to the millimetre
                let metres = (above / scale * 1000.0).round() / 1000.0;
                if OFFSET_M.contains(&metres) {
                    Ok(Spot {
                        height: HeightMode::Offset(metres),
                        ..ground
                    })
                } else {
                    Err(TOO_HIGH)
                }
            }
            _ => Ok(ground),
        }
    }

    /// The entry a click would add for `model` at `spot`; [`None`] while the project is not read.
    fn new_model(
        &self,
        model: &str,
        Spot { at, height, .. }: Spot,
    ) -> Option<Result<NewModel, impl std::fmt::Display + use<>>> {
        let session = self.edit.session()?;
        Some(session.source.frame.to_geo(at.x, at.y).map(|at| NewModel {
            model: model.to_string(),
            at,
            yaw_deg: self.place_yaw,
            pitch_deg: 0.0,
            roll_deg: 0.0,
            scale: 1.0,
            height,
            // the ground under a bridge is not shaped to what stands on the bridge
            earthwork: matches!(height, HeightMode::Offset(_)).then_some(Earthwork::None),
            by: By::User,
        }))
    }

    /// The model that hangs at the pointer in the 3D view: the entry a click would make there, with an id of no entry.
    #[must_use]
    pub(in crate::gui) fn hanging_model(&self) -> Option<PlacedModel> {
        if self.tool != ToolId::ADD || self.views.active().kind() != ViewKind::ThreeD {
            return None;
        }
        let model = self.picked_model()?;
        let spot = self.spot(model, self.hover?, self.pointed.as_ref()?).ok()?;
        // a point that has no place on the globe hangs nothing; the click says why
        let new = self.new_model(model, spot)?.ok()?;
        Some(PlacedModel::from_new(GHOST_ID, new))
    }

    /// The model of the object `key`, as the last build or the edits have it.
    fn model_of(&self, key: &ObjectKey) -> Option<String> {
        match key {
            ObjectKey::Placed(id) => {
                let models = &self.edit.session()?.source.objects.models;
                Some(models.iter().find(|m| m.id == *id)?.model.clone())
            }
            ObjectKey::Built(id) => {
                let built = self.boxed_roads()?;
                // only the list that has it: this is asked every frame. A plant has no top to stand on
                let objects = leaning_of(&built, &id.preset)
                    .map_or(&built.objects, |leaning| &leaning.objects);
                let object = objects.iter().find(|o| o.id.as_ref() == Some(id))?;
                Some(object.model.clone())
            }
            ObjectKey::Bridge(entry) => {
                let built = self.boxed_roads()?;
                let (index, _) = built.bridge_entries.iter().find(|(_, e)| e == entry)?;
                Some(built.objects.get(*index)?.model.clone())
            }
        }
    }

    /// The status line while Place is the tool and a model is picked: what it would put down and how it is turned.
    #[must_use]
    pub(in crate::gui) fn place_status(&self) -> Option<Cow<'static, str>> {
        if self.tool != ToolId::ADD {
            return None;
        }
        let model = self.picked_model()?;
        let mut on_what = String::new();
        if let Some((at, on)) = self.hover.zip(self.pointed.as_ref()) {
            match (self.spot(model, at, on), &on.hit) {
                (Err(why), _) => return Some(Cow::Borrowed(why)),
                (Ok(Spot { below: true, .. }), _) => on_what.push_str(" on the ground below"),
                (
                    Ok(Spot {
                        height: HeightMode::Offset(_),
                        ..
                    }),
                    Hit::Object(key),
                ) => {
                    let name = self.model_of(key).map(|model| model_name(&model));
                    on_what = format!(" on {}", name.as_deref().unwrap_or("an object"));
                }
                _ => {}
            }
        } else if self.views.active().kind() == ViewKind::ThreeD {
            // the pointer is in the sky, where a click does nothing
            return Some(Cow::Owned(format!(
                "Place: point at the ground or at the top of something to place {}.",
                model_name(model)
            )));
        }
        Some(Cow::Owned(format!(
            "Place: click to place {}{on_what}. Alt+wheel turns it ({:.0}°).",
            model_name(model),
            self.place_yaw
        )))
    }

    /// Alt+wheel turns what Place would put down, while the pointer is over the map; Shift+Alt turns it by
    /// [`TURN_FINE_DEG`] instead of [`TURN_DEG`].
    pub(in crate::gui) fn place_wheel(&mut self, ui: &egui::Ui) {
        if self.tool != ToolId::ADD || self.hover.is_none() {
            return;
        }
        // the wheel's own events, as the brush takes them: the smoothed scroll is spread over later frames
        let (modifiers, turned) = ui.input(|input| {
            let turned = input
                .events
                .iter()
                .filter_map(|event| match event {
                    egui::Event::MouseWheel { delta, .. } => Some(delta.y),
                    _ => None,
                })
                .sum::<f32>();
            (input.modifiers, turned)
        });
        if turned == 0.0 || !modifiers.alt {
            return;
        }
        let step = if modifiers.shift {
            TURN_FINE_DEG
        } else {
            TURN_DEG
        };
        let step = if turned > 0.0 { step } else { -step };
        self.place_yaw = wrap_yaw(self.place_yaw + step);
    }

    /// Ctrl+G: the selected placed model, copied as it is, [`DUPLICATE_OFFSET_M`] map metres east; the copy is
    /// selected. One edit.
    pub(in crate::gui) fn duplicate_selection(&mut self) {
        let selected = self.selected_model();
        let Some(model) = selected.and_then(|id| placed_model(self, id)) else {
            return;
        };
        let Some(origin) = self.model_origin(&model) else {
            return;
        };
        let geo = self.edit.session().map(|session| {
            session
                .source
                .frame
                .to_geo(origin.x + DUPLICATE_OFFSET_M, origin.y)
        });
        let at = match geo {
            Some(Ok(at)) => at,
            Some(Err(error)) => {
                self.set_edit_problem(format!("The edit cannot be made: {error}"));
                return;
            }
            None => return,
        };
        let new = NewModel {
            at,
            by: By::User,
            ..to_new(&model)
        };
        if let Ok(copy) = self.edit_objects(|objects, _| objects.add_model(new)) {
            self.select_model(copy);
        }
    }

    /// Changes one property of the placed model `id`: one edit, one undo step. A change that changes nothing is not
    /// an edit; Delete takes the model and the shapes attached to it away.
    pub(in crate::gui) fn change_model(
        &mut self,
        id: u64,
        change: &ModelChange,
    ) -> Result<(), String> {
        let Some(model) = placed_model(self, id) else {
            return Err("The edit cannot be made: the model is not there any more".to_string());
        };
        if *change == ModelChange::Delete {
            return self.delete_object(id);
        }
        match changed(&model, change) {
            Some(new) => self.replace_model(&PlacedModel::from_new(id, new)),
            None => Ok(()),
        }
    }

    /// Stores `model` in place of the entry with its id: one edit, one undo step. One that is the same is not an edit.
    pub(super) fn replace_model(&mut self, model: &PlacedModel) -> Result<(), String> {
        if placed_model(self, model.id).as_ref() == Some(model) {
            return Ok(());
        }
        self.edit_objects(|objects, _| objects.replace_model(model.id, to_new(model)))
    }

    /// The footprints of the placed models, one that the gizmo drags as it is now, the selected one with a handle at its
    /// origin, and on the map the ghost of the model Place would put down at the pointer. The 3D view shows that one as
    /// a box.
    #[must_use]
    pub(in crate::gui) fn model_shapes(&self) -> Vec<OverlayShape> {
        let Some(session) = self.edit.session() else {
            return Vec::new();
        };
        let selected = self.selected_model();
        let mut shapes = Vec::new();
        for entry in &session.source.objects.models {
            let model = match self.gizmo.dragged() {
                Some(Subject::Model(dragged)) if dragged.id == entry.id => dragged,
                _ => entry,
            };
            let Some(origin) = self.model_origin(model) else {
                continue;
            };
            let unit = model.scale;
            let is_selected = selected == Some(model.id);
            shapes.push(OverlayShape::Footprint {
                points: outline_of(
                    self.footprint(None, &model.model),
                    origin,
                    model.yaw_deg,
                    unit,
                )
                .unwrap_or_default(),
                at: origin,
                yaw_rad: model.yaw_deg.to_radians(),
                ghost: false,
                selected: is_selected,
            });
            if is_selected {
                shapes.push(OverlayShape::Handle(origin));
            }
        }
        if self.tool == ToolId::ADD
            && self.views.active().kind() == ViewKind::Map
            && let (Some(model), Some(pointer)) = (self.picked_model(), self.hover)
        {
            shapes.push(OverlayShape::Footprint {
                points: outline_of(
                    self.footprint(None, model),
                    pointer,
                    self.place_yaw,
                    // the ghost would be placed at scale 1
                    1.0,
                )
                .unwrap_or_default(),
                at: pointer,
                yaw_rad: self.place_yaw.to_radians(),
                ghost: true,
                selected: false,
            });
        }
        shapes
    }
}
