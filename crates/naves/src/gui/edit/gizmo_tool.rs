// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the gizmo of the 3D view does to the selected object: which handles it has, what a drag makes of it and the one
//! edit that saves the drag, and "follow the ground", which works in both views. The mathematics are in
//! [`super::gizmo`], the pointer is the view's (`viewport::terrain`).
//!
//! A drag keeps the object as it was at the press and works out every frame from that, so that what is shown during the
//! drag is what the release saves.

use std::borrow::Cow;
use std::sync::Arc;

use naves_core::catalog::PieceCatalog;
use naves_core::crosses::CROSS_PRESET;
use naves_core::edits::objects::{ObjectAction, ObjectEdit};
use naves_core::edits::{HeightMode, PlacedModel};
use naves_core::forestry::FOREST_PRESET;
use naves_core::heightmap::Heightmap;
use naves_core::objects::{Leaning, ObjectId, PlacedObject};
use naves_core::rocks::ROCK_PRESET;
use naves_core::vegetation::TREE_PRESET;
use naves_export::generate::Generated;
use naves_export::transform::Orientation;
use naves_render::{DVec3, ObjectKey};

use super::gizmo::{Axis, Handle, Pull, Turn, WORLD_AXES, axes_of, hundredths, level_axes};
use super::hit::Target;
use super::place::{
    self, MOVED_M, OFFSET_M, moved_by, placed_model, scaled, turned_yaw, with_height,
};
use crate::gui::NavesApp;
use crate::gui::shortcuts::ToolId;
use crate::gui::viewport::stand_ins::{Ghost, is_laid_on_the_ground, is_on_the_map, is_upright};
use crate::gui::viewport::{ViewEvent, ViewKind, WorldPoint};

/// A placed model that is lifted or lowered to nearer to the ground than this is put on it. In real metres, as the entry
/// has it; what counts as a top to place on is measured on the map ([`place`]).
const SET_DOWN_REAL_M: f64 = 0.05;
/// The least distance from the zero of a model at which the ground under it is read, in map metres.
const REACH_M: f64 = 0.5;
/// Why an object cannot follow the ground.
const UPRIGHT_STAYS: &str = "Follow the ground: houses, road and bridge parts always stand upright, the build turns them only by the yaw.";
const BUILT_STAYS: &str =
    "Follow the ground: what the build made has no pitch and roll of its own to change.";

const REPLACED_STAYS: &str = "What the build made is replaced by another model here and cannot be moved or turned as well. \
     Reset it first, or delete it and place the model yourself.";

/// An object of the last build, as it stands or as a drag has it.
#[derive(Debug, Clone, PartialEq)]
pub struct BuiltPose {
    /// Which one it is.
    pub id: ObjectId,
    /// The object; its place and its yaw may be those of a drag.
    pub object: PlacedObject,
    /// The height of its zero where the build put it.
    pub height: f32,
    /// How it is turned besides its yaw.
    pub orientation: Orientation,
    /// Where the build put it.
    pub built_at: WorldPoint,
}

/// The object the gizmo is at.
#[derive(Debug, Clone, PartialEq)]
pub enum Subject {
    /// A model the user placed: its entry, as it is or as the drag would save it.
    Model(PlacedModel),
    /// An object the build made.
    Built(BuiltPose),
}

impl Subject {
    /// The key of its box.
    #[must_use]
    pub fn key(&self) -> ObjectKey {
        match self {
            Subject::Model(model) => ObjectKey::Placed(model.id),
            Subject::Built(built) => ObjectKey::Built(built.id.clone()),
        }
    }

    /// Whether its box is of the layer Trees: a plant or a rock the build made.
    #[must_use]
    pub fn is_a_mark(&self) -> bool {
        matches!(self, Subject::Built(built) if super::built::is_mark(&built.id.preset))
    }

    fn yaw_deg(&self) -> f64 {
        match self {
            Subject::Model(model) => model.yaw_deg,
            Subject::Built(built) => built.object.yaw.to_degrees(),
        }
    }
}

/// A drag of the gizmo, or of the object itself, between the press and the release.
#[derive(Debug, Clone)]
struct Drag {
    tool: ToolId,
    start: Subject,
    /// The edit of an object of the build at the press: what the build made does not show that it has changed.
    edit: Option<ObjectEdit>,
    now: Subject,
}

/// How an object of a build stands. That a build does not have it is kept, too: a removed tree stays selected, and the
/// walk over all trees must not be made again for every frame.
#[derive(Debug)]
struct LookedUp {
    generated: Arc<Generated>,
    id: ObjectId,
    pose: Option<BuiltPose>,
}

/// What the editor keeps for the gizmo.
#[derive(Debug, Default)]
pub struct GizmoState {
    /// The axes are those of the object, not of the world. Not saved.
    pub local: bool,
    drag: Option<Drag>,
    /// The selected object of the build, and the build it was looked up in.
    built: Option<LookedUp>,
    /// What the status line says why it cannot follow the ground, and the tool that was in use.
    refused: Option<(Target, ToolId)>,
    /// How often an object of the build was looked up.
    #[cfg(test)]
    pub lookups: usize,
}

impl GizmoState {
    /// The object being dragged, as it is now.
    #[must_use]
    pub fn dragged(&self) -> Option<&Subject> {
        self.drag.as_ref().map(|drag| &drag.now)
    }

    /// Drops the drag; `true` when there was one.
    pub fn cancel(&mut self) -> bool {
        self.drag.take().is_some()
    }
}

/// What the 3D view shows and offers.
#[derive(Debug, Clone, PartialEq)]
pub struct Offer {
    /// The object, as it stands or as the drag has it.
    pub subject: Subject,
    /// The unit vectors of the axes.
    pub axes: [DVec3; 3],
    /// What can be dragged.
    pub handles: Vec<Handle>,
    /// The box that moves the object when it is dragged itself.
    pub body: Option<ObjectKey>,
    /// A drag is in progress.
    pub dragging: bool,
}

/// The tools the gizmo belongs to.
fn has_gizmo(tool: ToolId) -> bool {
    matches!(tool, ToolId::MOVE | ToolId::ROTATE | ToolId::SCALE)
}

/// Looks up the selected object of the build and forgets a drag whose tool, view or object is gone. Called every frame.
pub fn sync(app: &mut NavesApp) {
    app.forget_the_refusal();
    if !app.is_in_3d() || !has_gizmo(app.tool) {
        app.gizmo.drag = None;
        app.gizmo.built = None;
        return;
    }
    // in the 3D view an object is moved by the gizmo or by itself, never by the ground behind it
    app.model_drag = None;
    app.built_drag = None;
    let wanted = app.selected_built().zip(app.generated_roads());
    let known = app.gizmo.built.take();
    app.gizmo.built = wanted.map(|(id, generated)| match known {
        Some(known) if Arc::ptr_eq(&known.generated, &generated) && known.id == id => known,
        _ => {
            #[cfg(test)]
            {
                app.gizmo.lookups += 1;
            }
            LookedUp {
                pose: pose_of(&generated, &id),
                generated,
                id,
            }
        }
    });
    let gone = app.gizmo.drag.as_ref().is_some_and(|drag| {
        drag.tool != app.tool
            || app.subject().as_ref() != Some(&drag.start)
            || app.edit_of(&drag.start) != drag.edit
    });
    if gone {
        app.gizmo.drag = None;
    }
}

/// How the object `id` of the build stands.
fn pose_of(generated: &Generated, id: &ObjectId) -> Option<BuiltPose> {
    let find = |objects: &[PlacedObject]| objects.iter().position(|o| o.id.as_ref() == Some(id));
    let (object, height, orientation) = if id.preset == TREE_PRESET {
        let index = find(&generated.vegetation)?;
        (
            generated.vegetation.get(index)?,
            *generated.vegetation_heights.get(index)?,
            Orientation::Leaning(*generated.vegetation_tilts.get(index)?),
        )
    } else if let Some(leaning) = leaning_of(generated, &id.preset) {
        let index = find(&leaning.objects)?;
        (
            leaning.objects.get(index)?,
            *leaning.zeros_m.get(index)?,
            Orientation::Leaning(*leaning.tilts.get(index)?),
        )
    } else {
        let index = find(&generated.objects)?;
        let turned = Orientation::Free {
            pitch_rad: *generated.pitches.get(index)?,
            roll_rad: *generated.rolls.get(index)?,
        };
        (
            generated.objects.get(index)?,
            *generated.heights.get(index)?,
            turned,
        )
    };
    Some(BuiltPose {
        id: id.clone(),
        built_at: WorldPoint {
            x: object.x,
            y: object.y,
        },
        object: object.clone(),
        height,
        orientation,
    })
}

/// The forest objects, the rocks or the crosses of the build, whichever `preset` made.
pub(super) fn leaning_of<'a>(generated: &'a Generated, preset: &str) -> Option<&'a Leaning> {
    match preset {
        FOREST_PRESET => Some(&generated.forestry),
        ROCK_PRESET => Some(&generated.rocks),
        CROSS_PRESET => Some(&generated.crosses),
        _ => None,
    }
}

/// What the gizmo offers for `subject` while `tool` is in use, and along which axes.
fn offer(
    subject: &Subject,
    tool: ToolId,
    local: bool,
    height_scale: f64,
    roads: Option<&PieceCatalog>,
) -> ([DVec3; 3], Vec<Handle>) {
    let axes = |own: [DVec3; 3]| if local { own } else { WORLD_AXES };
    match (tool, subject) {
        (ToolId::MOVE, _) => {
            let mut handles = vec![Handle::Move(Axis::X), Handle::Move(Axis::Y)];
            if let Subject::Model(model) = subject
                && height_scale > f64::EPSILON
                && !is_laid_on_the_ground(roads, &model.model)
            {
                handles.push(Handle::Move(Axis::Z));
            }
            (axes(level_axes(subject.yaw_deg())), handles)
        }
        (ToolId::ROTATE, Subject::Model(model)) if !is_upright(roads, None, &model.model) => (
            axes(axes_of(turn_of(model))),
            [Axis::X, Axis::Y, Axis::Z].map(Handle::Turn).to_vec(),
        ),
        (ToolId::ROTATE, _) => (WORLD_AXES, vec![Handle::Turn(Axis::Z)]),
        (ToolId::SCALE, Subject::Model(_)) => (WORLD_AXES, vec![Handle::Scale]),
        _ => (WORLD_AXES, Vec::new()),
    }
}

fn turn_of(model: &PlacedModel) -> Turn {
    Turn {
        yaw_deg: model.yaw_deg,
        pitch_deg: model.pitch_deg,
        roll_deg: model.roll_deg,
    }
}

/// `model` turned as `turn` says.
fn with_turn(model: &PlacedModel, turn: Turn) -> PlacedModel {
    PlacedModel {
        yaw_deg: turn.yaw_deg,
        pitch_deg: turn.pitch_deg,
        roll_deg: turn.roll_deg,
        ..model.clone()
    }
}

/// An event of the 3D view; `true` when it was one of the gizmo.
pub fn event(app: &mut NavesApp, event: &ViewEvent) -> bool {
    match event {
        ViewEvent::Grab => {
            app.notice = None;
            app.no_3d_notice = None;
            app.gizmo.drag = app.subject().map(|start| Drag {
                tool: app.tool,
                edit: app.edit_of(&start),
                now: start.clone(),
                start,
            });
        }
        ViewEvent::Pull(pull) => {
            let start = app.gizmo.drag.as_ref().map(|drag| drag.start.clone());
            // what cannot be asked for leaves the object where it was last
            if let Some(now) = start.and_then(|start| app.pulled(&start, *pull))
                && let Some(drag) = &mut app.gizmo.drag
            {
                drag.now = now;
            }
        }
        ViewEvent::LetGo => {
            if let Some(drag) = app.gizmo.drag.take()
                && drag.now != drag.start
            {
                save(app, drag);
            }
        }
        _ => return false,
    }
    true
}

/// The one edit of a drag that changed something.
fn save(app: &mut NavesApp, drag: Drag) {
    match (drag.start, drag.now) {
        (Subject::Model(_), Subject::Model(model)) => {
            let id = model.id;
            // an error is a problem already
            if app.replace_model(&model).is_ok() {
                // its marker is where it stands now
                app.select_model(id);
            }
        }
        (Subject::Built(start), Subject::Built(now)) => {
            let Some(object) = super::built::generated_of(&start.object) else {
                return;
            };
            let to = WorldPoint {
                x: now.object.x,
                y: now.object.y,
            };
            let turned = now.object.yaw.to_bits() != start.object.yaw.to_bits();
            let action = if turned {
                // the way through radians leaves its trace in the last digits
                app.turned_built(&object, hundredths(now.object.yaw.to_degrees()))
            } else {
                app.moved_built(&object, to, object.yaw.to_degrees())
            };
            if let Some(action) = action {
                app.edit_built(&object, action).ok(); // an error is a problem already
            }
        }
        // a drag never makes one of the other
        _ => {}
    }
}

/// How `model` stands when its pitch and roll follow the ground: as the plane through the `heights` at the ends of its
/// footprint, `(forward, backward, right, left)` map metres from its zero at `at`, on a map of the side `size_m`.
#[must_use]
fn laid_on(
    model: &PlacedModel,
    at: WorldPoint,
    reach: [f64; 4],
    heights: &Heightmap,
    size_m: f64,
) -> PlacedModel {
    let [right, forward, _] = level_axes(model.yaw_deg);
    let zero = DVec3::new(at.x, at.y, 0.0);
    // how far the map goes from the zero along `way`
    let room = |way: DVec3| {
        let to_the_edge = |from: f64, step: f64| {
            if step.abs() < 1e-9 {
                f64::INFINITY // along this edge
            } else if step > 0.0 {
                (size_m - from) / step
            } else {
                from / -step
            }
        };
        to_the_edge(zero.x, way.x)
            .min(to_the_edge(zero.y, way.y))
            .max(0.0)
    };
    // how much the ground rises per metre along `way`, read `ahead` and `back` metres from the zero, or at the edge of
    // the map before that
    let rise = |way: DVec3, ahead: f64, back: f64| {
        let end = |metres: f64| {
            let to = zero + way * metres;
            // the last digits may still be beyond it
            let (x, y) = (to.x.clamp(0.0, size_m), to.y.clamp(0.0, size_m));
            (DVec3::new(x, y, 0.0).dot(way), heights.sample_game(x, y))
        };
        let ((to, high), (from, low)) = (end(ahead.min(room(way))), end(-back.min(room(-way))));
        let run = to - from;
        if run > f64::EPSILON {
            (high - low) / run
        } else {
            0.0
        }
    };
    let [ahead, back, on_the_right, on_the_left] = reach;
    let forward = (forward + DVec3::Z * rise(forward, ahead, back)).normalize_or_zero();
    let across = right + DVec3::Z * rise(right, on_the_right, on_the_left);
    let up = across.cross(forward).normalize_or_zero();
    let turn = Turn::of_axes([forward.cross(up), forward, up]);
    // the yaw stays to the last digit
    with_turn(
        model,
        Turn {
            yaw_deg: model.yaw_deg,
            ..turn
        },
    )
}

impl NavesApp {
    /// Whether the 3D view is shown.
    #[must_use]
    pub(in crate::gui) fn is_in_3d(&self) -> bool {
        self.views.active().kind() == ViewKind::ThreeD
    }

    /// The selected object as it stands: a placed model, or an object of the build unless it is taken away or replaced.
    /// For Move it has the turn that an edit gave it since the build: a move keeps that.
    fn subject(&self) -> Option<Subject> {
        if let Some(id) = self.selected_model() {
            return placed_model(self, id).map(Subject::Model);
        }
        let pose = self.gizmo.built.as_ref()?.pose.as_ref()?;
        let mut pose = pose.clone();
        match self.object_edit(&pose.id).map(|edit| edit.edit) {
            Some(ObjectAction::Deleted | ObjectAction::Replaced { .. }) => return None,
            Some(ObjectAction::Moved { yaw_deg, .. }) if self.tool == ToolId::MOVE => {
                pose.object.yaw = yaw_deg.to_radians();
            }
            _ => {}
        }
        Some(Subject::Built(pose))
    }

    /// The edit there is of an object of the build; a placed model is its own entry.
    fn edit_of(&self, subject: &Subject) -> Option<ObjectEdit> {
        match subject {
            Subject::Model(_) => None,
            Subject::Built(built) => self.object_edit(&built.id),
        }
    }

    /// What the 3D view shows of the gizmo now.
    #[must_use]
    pub(in crate::gui) fn gizmo_offer(&self) -> Option<Offer> {
        if !self.is_in_3d() || !has_gizmo(self.tool) {
            return None;
        }
        let dragged = self.gizmo.dragged();
        let subject = dragged.cloned().or_else(|| self.subject())?;
        let (axes, handles) = offer(
            &subject,
            self.tool,
            self.gizmo.local,
            self.form.project.scale.height,
            self.catalog.as_deref(),
        );
        Some(Offer {
            body: (self.tool == ToolId::MOVE).then(|| subject.key()),
            axes,
            handles,
            dragging: dragged.is_some(),
            subject,
        })
    }

    /// The object the 3D view draws by itself: the model that hangs at the pointer, or the one that is dragged.
    #[must_use]
    pub(in crate::gui) fn ghost(&self) -> Option<Ghost> {
        let dragged = self.gizmo.dragged().cloned().map(Ghost::Dragged);
        dragged.or_else(|| self.hanging_model().map(Ghost::Hanging))
    }

    /// What `pull` makes of `start`; `start` as it is for a pull that changes nothing, and [`None`] for what cannot be:
    /// a place that is not on the map.
    fn pulled(&self, start: &Subject, pull: Pull) -> Option<Subject> {
        let source = &self.edit.session()?.source;
        match start {
            Subject::Model(model) => {
                let new = match pull {
                    Pull::Level(by) => {
                        let moved = moved_by(&source.frame, model, (by.x, by.y)).ok()?;
                        let (x, y) = source.frame.to_map(moved.at.0, moved.at.1).ok()?;
                        is_on_the_map(source.map_size_m, x, y).then_some(moved)?
                    }
                    Pull::Lift(metres) => lifted(model, metres / self.form.project.scale.height)?,
                    Pull::Around { axis, deg } => {
                        with_turn(model, turn_of(model).dragged(axis, deg))
                    }
                    Pull::Times(ratio) => scaled(model, ratio),
                };
                Some(Subject::Model(new))
            }
            Subject::Built(built) => {
                let mut object = built.object.clone();
                match pull {
                    Pull::Level(by) if by.length() >= MOVED_M => {
                        object.x += by.x;
                        object.y += by.y;
                        if !is_on_the_map(source.map_size_m, object.x, object.y) {
                            return None;
                        }
                    }
                    Pull::Around { deg, .. } if deg.abs() > 0.0 => {
                        object.yaw = turned_yaw(object.yaw.to_degrees(), deg).to_radians();
                    }
                    _ => {}
                }
                Some(Subject::Built(BuiltPose {
                    object,
                    ..built.clone()
                }))
            }
        }
    }

    /// The status line while the gizmo's tools are used in the 3D view: what can be dragged, and why not more. On the map
    /// it says only why a replaced object of the build is not moved.
    #[must_use]
    pub(in crate::gui) fn gizmo_status(&self) -> Option<Cow<'static, str>> {
        let moves = self.tool == ToolId::MOVE || (self.tool == ToolId::ROTATE && self.is_in_3d());
        if moves
            && self
                .selected_built()
                .is_some_and(|id| self.is_replaced(&id))
        {
            return Some(Cow::Borrowed(REPLACED_STAYS));
        }
        if !self.is_in_3d() || !has_gizmo(self.tool) {
            return None;
        }
        let Some(Offer {
            subject, handles, ..
        }) = self.gizmo_offer()
        else {
            // Move without an object is the tool of the level
            return match self.tool {
                ToolId::ROTATE => Some(Cow::Borrowed("Rotate: select an object first.")),
                ToolId::SCALE => Some(Cow::Borrowed("Scale: select an object first.")),
                _ => None,
            };
        };
        let axes = if self.gizmo.local {
            "The axes are the object's"
        } else {
            "The axes are the world's"
        };
        let switch = self.bindings.key_of("axes.world").map_or_else(
            || format!("{axes}."),
            |key| format!("{axes}, {key} switches."),
        );
        let is_built = matches!(subject, Subject::Built(_));
        let text = match self.tool {
            ToolId::MOVE => {
                let up = handles.contains(&Handle::Move(Axis::Z));
                let why = if up || is_built {
                    ""
                } else if self.form.project.scale.height > f64::EPSILON {
                    " A road piece lies on the ground and has no height."
                } else {
                    " The height scale of the project is 0, so it cannot be lifted."
                };
                format!("Move: drag an arrow or the object.{why} {switch}")
            }
            ToolId::ROTATE if handles.len() > 1 => format!("Rotate: drag a ring. {switch}"),
            ToolId::ROTATE if is_built => {
                "Rotate: drag the ring. What the build made turns only around the vertical.".into()
            }
            ToolId::ROTATE => {
                "Rotate: drag the ring. Houses, road and bridge parts stand upright and turn only around the vertical."
                    .into()
            }
            _ if handles.is_empty() => {
                "Scale: what the build made keeps its size. Place a model to choose one.".into()
            }
            _ => "Scale: drag the handle away from the object to grow it, towards it to shrink.".into(),
        };
        Some(Cow::Owned(text))
    }

    /// Shift+X: the axes of the gizmo are the object's own, or the world's again. Not during a drag, which goes along the axis that
    /// was taken.
    pub(in crate::gui) fn switch_axes(&mut self) {
        if self.gizmo.drag.is_none() {
            self.gizmo.local = !self.gizmo.local;
        }
    }

    /// Says why the selected object cannot follow the ground, until another object or another tool is chosen.
    fn refuse(&mut self, why: &'static str) {
        self.notice = Some(why);
        let target = self.selection.as_ref().and_then(|s| s.target.clone());
        self.gizmo.refused = target.map(|target| (target, self.tool));
    }

    fn forget_the_refusal(&mut self) {
        let target = self.selection.as_ref().and_then(|s| s.target.as_ref());
        let is_still = |(of, tool): &(Target, ToolId)| Some(of) == target && *tool == self.tool;
        if self.gizmo.refused.as_ref().is_none_or(is_still) {
            return;
        }
        self.gizmo.refused = None;
        // something else may have been said since
        if matches!(self.notice, Some(UPRIGHT_STAYS | BUILT_STAYS)) {
            self.notice = None;
        }
    }

    /// Shift+G: the pitch and the roll of the selected placed model follow the ground under it, one edit. What has no
    /// pitch and roll stays, and the status line says why.
    pub(in crate::gui) fn follow_ground(&mut self) {
        self.notice = None;
        let Some(id) = self.selected_model() else {
            if self.selected_built().is_some() {
                self.refuse(BUILT_STAYS);
            }
            return;
        };
        let Some(model) = placed_model(self, id) else {
            return;
        };
        if is_upright(self.catalog.as_deref(), None, &model.model) {
            self.refuse(UPRIGHT_STAYS);
            return;
        }
        let (Some(at), Some(heights)) = (self.model_origin(&model), self.shown_heights()) else {
            return;
        };
        // how far the footprint goes along the axes of the model: forward, backward, to the right, to the left
        let mut reach = [REACH_M; 4];
        for (along, across) in self.footprint(None, &model.model).unwrap_or_default() {
            for (end, metres) in reach.iter_mut().zip([along, -along, across, -across]) {
                *end = end.max(metres * model.scale);
            }
        }
        let size_m = self.form.project.map_size_m();
        self.replace_model(&laid_on(&model, at, reach, &heights, size_m))
            .ok(); // an error is a problem already
    }
}

/// `model` lifted by `metres` real metres; [`None`] for a height that is no number.
fn lifted(model: &PlacedModel, metres: f64) -> Option<PlacedModel> {
    if !metres.is_finite() {
        return None;
    }
    // less than the file can hold is no lift
    if metres.abs() < 0.005 {
        return Some(model.clone());
    }
    let offset = hundredths(place::offset_of(model.height) + metres);
    let offset = offset.clamp(*OFFSET_M.start(), *OFFSET_M.end());
    let height = if offset.abs() < SET_DOWN_REAL_M {
        HeightMode::Ground
    } else {
        HeightMode::Offset(offset)
    };
    Some(with_height(model, height))
}
