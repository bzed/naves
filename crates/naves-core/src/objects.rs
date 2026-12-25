// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Objects with a stable identity, and the user's edits to them.
//!
//! A generated object is identified by where it comes from (spec 5.2): the stretch of road and its place
//! along it, not its position in a list. An edit (`edits/overrides.toml`) is pinned to that identity, so that
//! regenerating the map keeps it. If the object it was made for is gone, or has become something else, the
//! edit is kept exactly as it is and becomes an object of its own; a warning points at it.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::catalog::BridgeModel;
use crate::roadplace::{PlacedNetwork, PlacedRoad};

/// An edited object further than this from where it was generated is not the object the edit was for.
const SAME_OBJECT_M: f64 = 25.0;
/// The folder of the edits below a project.
const EDITS_DIR: &str = "edits";
/// The file of the overrides.
const OVERRIDES_FILE: &str = "overrides.toml";

/// Where a generated object comes from: `<preset>/<feature>/<slot>`, for example `road/123:1-5/4`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ObjectId {
    /// The thing it belongs to: a stretch id.
    pub feature: String,
    /// What made it (`road`).
    pub preset: String,
    /// Its place along the feature.
    pub slot: u32,
}

/// A text that is not an object id.
#[derive(Debug, thiserror::Error)]
#[error("not an object id: {0:?} (expected <preset>/<feature>/<slot>)")]
pub struct ObjectIdError(String);

impl fmt::Display for ObjectId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}/{}", self.preset, self.feature, self.slot)
    }
}

impl FromStr for ObjectId {
    type Err = ObjectIdError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let bad = || ObjectIdError(text.to_string());
        let (preset, rest) = text.split_once('/').ok_or_else(bad)?;
        let (feature, slot) = rest.rsplit_once('/').ok_or_else(bad)?;
        if preset.is_empty() || feature.is_empty() {
            return Err(bad());
        }
        Ok(ObjectId {
            feature: feature.to_string(),
            preset: preset.to_string(),
            slot: slot.parse().map_err(|_| bad())?,
        })
    }
}

impl Serialize for ObjectId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for ObjectId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

/// An object as the generator makes it.
#[derive(Debug, Clone, PartialEq)]
pub struct GeneratedObject {
    /// Its identity.
    pub id: ObjectId,
    /// Model path.
    pub model: String,
    /// East, in map metres.
    pub x: f64,
    /// North, in map metres.
    pub y: f64,
    /// Rotation in radians clockwise from north.
    pub yaw: f64,
    /// Uniform scale of the model: 1 for everything the build places (bridges are not scaled); a moved object
    /// keeps the scale of what it was generated from. Never stored in the overrides.
    pub scale: f64,
}

/// What the user did to an object.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Override {
    /// Put somewhere else.
    Moved {
        /// East.
        x: f64,
        /// North.
        y: f64,
        /// Rotation.
        yaw: f64,
    },
    /// Taken away.
    Deleted,
    /// Another model in its place.
    Replaced {
        /// The new model path.
        model: String,
    },
}

/// An edit and the object it was made for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PinnedEdit {
    /// The object it belongs to.
    pub id: ObjectId,
    /// The model that object had when the edit was made.
    pub generated_model: String,
    /// Where that object was.
    pub generated_at: (f64, f64),
    /// How that object was turned, in radians clockwise from north. Files from before this field was
    /// written read as 0.
    #[serde(default)]
    pub generated_yaw: f64,
    /// What was done.
    pub edit: Override,
}

/// All edits of a project.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Overrides {
    /// The edits, in the order they were made.
    #[serde(default)]
    pub edits: Vec<PinnedEdit>,
}

/// Why the overrides cannot be read or written.
#[derive(Debug, thiserror::Error)]
pub enum OverridesError {
    /// A file operation failed.
    #[error("{}: {source}", path.display())]
    Io {
        /// The file or folder.
        path: PathBuf,
        /// The underlying error.
        source: std::io::Error,
    },
    /// The file is not valid.
    #[error("the overrides are damaged: {0}")]
    Parse(#[from] toml::de::Error),
    /// An edit holds a value that cannot be used.
    #[error("the overrides are not usable: the edit of {id} has {field} {problem}")]
    Invalid {
        /// The object the edit belongs to.
        id: ObjectId,
        /// The field of the edit.
        field: &'static str,
        /// What is wrong with it.
        problem: &'static str,
    },
    /// The overrides cannot be written as TOML.
    #[error("the overrides cannot be written: {0}")]
    Write(#[from] toml::ser::Error),
}

impl Overrides {
    /// Reads the overrides from TOML text.
    ///
    /// # Errors
    /// [`OverridesError::Parse`] if the text is not a valid list of edits, [`OverridesError::Invalid`] if an
    /// edit holds a number that is not finite (TOML allows `nan` and `inf`) or a model path that cannot be
    /// used (see [`crate::edits::objects::check_model_path`]).
    pub fn parse(text: &str) -> Result<Overrides, OverridesError> {
        let overrides: Overrides = toml::from_str(text)?;
        overrides.validate()?;
        Ok(overrides)
    }

    /// Checks that every edit can be used: finite numbers, and model paths the build can join to its folder
    /// (relative, printable ASCII, no empty part, no `..`, no drive letter; see
    /// [`crate::edits::objects::check_model_path`]).
    ///
    /// # Errors
    /// [`OverridesError::Invalid`] for the first edit that cannot be used.
    pub fn validate(&self) -> Result<(), OverridesError> {
        for edit in &self.edits {
            let bad = |field, problem| OverridesError::Invalid {
                id: edit.id.clone(),
                field,
                problem,
            };
            let finite = |field: &'static str, value: f64| {
                if value.is_finite() {
                    Ok(())
                } else {
                    Err(bad(field, "a number that is not finite"))
                }
            };
            let model = |field: &'static str, path: &str| {
                crate::edits::objects::check_model_path(path).map_err(|problem| bad(field, problem))
            };
            finite("generated_at", edit.generated_at.0)?;
            finite("generated_at", edit.generated_at.1)?;
            finite("generated_yaw", edit.generated_yaw)?;
            model("generated_model", &edit.generated_model)?;
            match &edit.edit {
                Override::Moved { x, y, yaw } => {
                    finite("x", *x)?;
                    finite("y", *y)?;
                    finite("yaw", *yaw)?;
                }
                Override::Deleted => {}
                Override::Replaced { model: name } => model("model", name)?,
            }
        }
        Ok(())
    }

    fn path(dir: &Path) -> PathBuf {
        dir.join(EDITS_DIR).join(OVERRIDES_FILE)
    }

    /// Reads `edits/overrides.toml` below `dir`; a missing file is an empty list.
    ///
    /// # Errors
    /// [`OverridesError`] if the file exists but cannot be read or is damaged.
    pub fn load(dir: &Path) -> Result<Overrides, OverridesError> {
        let path = Self::path(dir);
        match std::fs::read_to_string(&path) {
            Ok(text) => Self::parse(&text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Overrides::default()),
            Err(source) => Err(OverridesError::Io { path, source }),
        }
    }

    /// Writes `edits/overrides.toml` below `dir`, atomically.
    ///
    /// # Errors
    /// [`OverridesError`] if the file cannot be written or an edit cannot be used (see [`Overrides::validate`]).
    pub fn save(&self, dir: &Path) -> Result<(), OverridesError> {
        self.validate()?;
        let path = Self::path(dir);
        let folder = dir.join(EDITS_DIR);
        let io = |path: &Path| {
            let path = path.to_path_buf();
            move |source| OverridesError::Io { path, source }
        };
        std::fs::create_dir_all(&folder).map_err(io(&folder))?;
        let text = toml::to_string_pretty(self)?;
        let temp = tempfile::NamedTempFile::new_in(&folder).map_err(io(&folder))?;
        std::fs::write(temp.path(), text).map_err(io(temp.path()))?;
        temp.persist(&path).map_err(|e| io(&path)(e.error))?;
        Ok(())
    }
}

/// An object as it ends up in the world.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedObject {
    /// The generated object it is, or `None` for an edit that outlived its object.
    pub id: Option<ObjectId>,
    /// Model path.
    pub model: String,
    /// East.
    pub x: f64,
    /// North.
    pub y: f64,
    /// Rotation.
    pub yaw: f64,
    /// Uniform scale of the model: the generated one for an object that was generated (and only moved),
    /// 1 for a replaced or an orphaned one.
    pub scale: f64,
}

/// An edit that outlived its object, kept as an object of its own.
#[derive(Debug, Clone, PartialEq)]
pub struct OrphanedEdit {
    /// The object the edit was made for.
    pub id: ObjectId,
    /// Where the edit's object now is.
    pub at: (f64, f64),
}

/// What an edit does to the object it took: `false` if it deleted it.
pub(crate) fn apply_override(object: &mut PlacedObject, edit: &Override) -> bool {
    match edit {
        Override::Deleted => return false,
        Override::Moved { x, y, yaw } => (object.x, object.y, object.yaw) = (*x, *y, *yaw),
        Override::Replaced { model } => {
            object.model.clone_from(model);
            // the scale was made for the old model
            object.scale = 1.0;
        }
    }
    true
}

/// The object of its own that an edit that found no object becomes; `None` for a deletion.
pub(crate) fn orphan_object(edit: &PinnedEdit) -> Option<PlacedObject> {
    match &edit.edit {
        Override::Deleted => None,
        Override::Moved { x, y, yaw } => Some(PlacedObject {
            id: None,
            model: edit.generated_model.clone(),
            x: *x,
            y: *y,
            yaw: *yaw,
            scale: 1.0,
        }),
        Override::Replaced { model } => Some(PlacedObject {
            id: None,
            model: model.clone(),
            x: edit.generated_at.0,
            y: edit.generated_at.1,
            yaw: edit.generated_yaw,
            scale: 1.0,
        }),
    }
}

/// A pair of an edit and an object that could take it: the distance, the edit's id, the object's id, the object's index.
pub(crate) type EditPair<'a> = (f64, &'a ObjectId, &'a ObjectId, usize);

/// Nearest pair first; on the same distance the edit whose id sorts first, then the object.
pub(crate) fn pair_order(a: &EditPair<'_>, b: &EditPair<'_>) -> std::cmp::Ordering {
    a.0.total_cmp(&b.0)
        .then_with(|| a.1.cmp(b.1))
        .then_with(|| a.2.cmp(b.2))
        .then_with(|| a.3.cmp(&b.3))
}

/// Applies the edits to the generated objects.
///
/// An edit takes the object it names when that object still is the one the edit was made for: the same model, within
/// 25 m of where it was. An edit whose object was renamed keeps following it by place: it takes the nearest object of
/// the same model that no other edit has taken, when that one lies within 25 m of where the edit's object was. An
/// object takes at most one edit; of two edits that want the same object the nearer one wins, and on the same distance
/// the one whose object id sorts first.
///
/// An edit that finds no object at all was made for something that is gone: it is kept exactly as it is and becomes
/// an object of its own, and is reported. A deletion with no object left has nothing to keep and is dropped silently.
///
/// Gives back the objects of the world in the order of the generated objects, the edits that found no object, and the
/// ids of the edits that took one, in the order of their ids (a deletion that found nothing to delete is not among
/// them).
#[must_use]
pub fn apply_overrides(
    generated: &[GeneratedObject],
    overrides: &Overrides,
) -> (Vec<PlacedObject>, Vec<OrphanedEdit>, Vec<ObjectId>) {
    // a later edit of the same object replaces an earlier one
    let mut edits: BTreeMap<&ObjectId, &PinnedEdit> = BTreeMap::new();
    for edit in &overrides.edits {
        edits.insert(&edit.id, edit);
    }
    let near = |edit: &PinnedEdit, object: &GeneratedObject| {
        edit.generated_model == object.model
            && (object.x - edit.generated_at.0).hypot(object.y - edit.generated_at.1)
                <= SAME_OBJECT_M
    };
    // the edit each object takes, first by name
    let mut assigned: Vec<Option<&PinnedEdit>> = generated
        .iter()
        .map(|object| edits.get(&object.id).copied().filter(|e| near(e, object)))
        .collect();
    let mut taken: BTreeSet<&ObjectId> = assigned.iter().flatten().map(|e| &e.id).collect();
    // then by place, for the edits that did not find their object: every pair of an untaken edit and an untaken
    // object of its model within reach, nearest first, and each takes what is still free, so that the nearer edit
    // wins and not the one whose id sorts first
    let mut pairs: Vec<EditPair<'_>> = Vec::new();
    for (&id, &edit) in &edits {
        if taken.contains(&id) {
            continue;
        }
        for (index, (object, slot)) in generated.iter().zip(&assigned).enumerate() {
            if slot.is_some() || object.model != edit.generated_model {
                continue;
            }
            let distance = (object.x - edit.generated_at.0).hypot(object.y - edit.generated_at.1);
            if distance <= SAME_OBJECT_M {
                pairs.push((distance, id, &object.id, index));
            }
        }
    }
    pairs.sort_by(pair_order);
    for (_, id, _, index) in pairs {
        if taken.contains(&id) {
            continue;
        }
        if let Some(slot) = assigned.get_mut(index)
            && slot.is_none()
            && let Some(&edit) = edits.get(id)
        {
            *slot = Some(edit);
            taken.insert(id);
        }
    }
    let mut placed = Vec::new();
    for (object, edit) in generated.iter().zip(assigned) {
        let mut object = PlacedObject {
            id: Some(object.id.clone()),
            model: object.model.clone(),
            x: object.x,
            y: object.y,
            yaw: object.yaw,
            scale: object.scale,
        };
        if let Some(edit) = edit
            && !apply_override(&mut object, &edit.edit)
        {
            continue;
        }
        placed.push(object);
    }
    let mut orphans = Vec::new();
    for (id, edit) in edits {
        if taken.contains(&id) {
            continue;
        }
        // a deletion has nothing to keep
        let Some(object) = orphan_object(edit) else {
            continue;
        };
        orphans.push(OrphanedEdit {
            id: id.clone(),
            at: (object.x, object.y),
        });
        placed.push(object);
    }
    // the edits that took an object, in the order of their ids
    (placed, orphans, taken.into_iter().cloned().collect())
}

/// The road objects of a placed network: one per piece, junction, bridge and end cap, identified by the
/// stretch and slot they sit on. A step of a panel grid is `abreast` objects side by side across the road,
/// centred on the line (to the left of the line's heading, the one of `road.start`), the first of them with
/// the id of the road and the others with the preset `road-<n>`.
#[must_use]
pub fn road_objects(net: &PlacedNetwork) -> Vec<GeneratedObject> {
    let mut objects = Vec::new();
    for road in &net.roads {
        let columns = road.abreast.max(1);
        let cell = road.width / f64::from(u32::try_from(columns).unwrap_or(u32::MAX));
        // to the left of the line
        let (sin, cos) = road.start.heading.sin_cos();
        let (left_x, left_y) = (-cos, sin);
        for column in 0..columns {
            let offset = (f64::from(u32::try_from(column).unwrap_or(u32::MAX))
                - f64::from(u32::try_from(columns - 1).unwrap_or(u32::MAX)) / 2.0)
                * cell;
            let (x, y) = if columns > 1 {
                (
                    road.origin.x + offset * left_x,
                    road.origin.y + offset * left_y,
                )
            } else {
                (road.origin.x, road.origin.y)
            };
            objects.push(GeneratedObject {
                id: road_object_id(road, column),
                model: road.model.clone(),
                x,
                y,
                yaw: road.origin.heading,
                scale: road.scale,
            });
        }
    }
    objects
}

/// The id of the object of `road` in `column` of its step (0 for a road that is one object).
#[must_use]
pub fn road_object_id(road: &PlacedRoad, column: usize) -> ObjectId {
    ObjectId {
        feature: road.slot.stretch.clone(),
        preset: if column == 0 {
            "road".to_string()
        } else {
            format!("road-{column}")
        },
        slot: road.slot.index,
    }
}

/// A tilt of an object away from the vertical: the angle and the compass direction it leans to, both in radians.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Tilt {
    /// The angle from the vertical.
    pub angle: f64,
    /// The direction it leans to, clockwise from north.
    pub azimuth: f64,
}

/// Placed objects that may lean: each with the height of its author's zero and its tilt, in step.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Leaning {
    /// The objects.
    pub objects: Vec<PlacedObject>,
    /// The height of the author's zero of each object, in metres.
    pub zeros_m: Vec<f32>,
    /// The tilt of each object.
    pub tilts: Vec<Tilt>,
}

/// The images of a model's x, y and z axes, each as (east, up, north), of an object turned by `yaw` radians
/// clockwise from north, then leaned by `tilt` (after the yaw, so that its up axis leans towards the compass
/// direction of the tilt) and scaled by `scale`.
#[must_use]
pub fn leaned_axes(yaw: f64, scale: f64, tilt: Tilt) -> [[f64; 3]; 3] {
    // Rodrigues' rotation by `angle` about the horizontal axis (lean_z, 0, -lean_x), which turns the up axis
    // towards (lean_x, 0, lean_z)
    let (lean_x, lean_z) = tilt.azimuth.sin_cos();
    let (ax, az) = (lean_z, -lean_x);
    let (s, c) = tilt.angle.sin_cos();
    let k = 1.0 - c;
    let lean = [
        [c + ax * ax * k, -az * s, ax * az * k],
        [az * s, c, -ax * s],
        [ax * az * k, ax * s, c + az * az * k],
    ];
    let (sin_y, cos_y) = yaw.sin_cos();
    // the images under the yaw alone
    let turned = [[cos_y, 0.0, -sin_y], [0.0, 1.0, 0.0], [sin_y, 0.0, cos_y]];
    turned.map(|axis| {
        lean.map(|line| {
            let value: f64 = line.iter().zip(axis).map(|(l, a)| l * a).sum();
            value * scale
        })
    })
}

fn narrow(v: f64) -> f32 {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "world file values are 32 bit floats"
    )]
    let narrowed = v as f32;
    narrowed
}

/// The 8WVR transform of a piece turned by `yaw` and standing at `ground_height`: the rotation column by
/// column (the images of the model's x, y and z axes), each multiplied by the object's scale, then position x,
/// height, y. The pieces are not pitched: the engine drapes them on the terrain.
#[must_use]
pub fn piece_transform(object: &PlacedObject, ground_height: f32) -> [f32; 12] {
    let (sin, cos) = object.yaw.sin_cos();
    let scale = object.scale;
    let (sin, cos) = (narrow(sin * scale), narrow(cos * scale));
    let up = narrow(scale);
    // `0.0 - sin` and not `-sin`: a yaw of zero must not write a negative zero into the world file
    [
        cos,
        0.0,
        0.0 - sin,
        0.0,
        up,
        0.0,
        sin,
        0.0,
        cos,
        narrow(object.x),
        ground_height,
        narrow(object.y),
    ]
}

/// [`piece_transform`] of a piece that is also tilted by `pitch` radians about its own horizontal axis across its
/// heading, nose up where `pitch` is positive: what a rigid piece of track needs on a profile with a grade (see
/// [`crate::rail::PITCH_PIECES`]). With a pitch of zero it is [`piece_transform`], bit for bit.
#[must_use]
pub fn piece_transform_pitched(object: &PlacedObject, ground_height: f32, pitch: f64) -> [f32; 12] {
    let mut transform = piece_transform(object, ground_height);
    if pitch.abs() <= f64::EPSILON {
        return transform;
    }
    let (sin, cos) = object.yaw.sin_cos();
    let (p_sin, p_cos) = pitch.sin_cos();
    let scale = object.scale;
    // the images of the model's y (up) and z (forward) axes turned about the axis across the heading
    let up = [-p_sin * sin, p_cos, -p_sin * cos];
    let forward = [p_cos * sin, p_sin, p_cos * cos];
    for (slot, value) in transform[3..6].iter_mut().zip(up) {
        *slot = narrow(value * scale);
    }
    for (slot, value) in transform[6..9].iter_mut().zip(forward) {
        *slot = narrow(value * scale);
    }
    transform
}

/// How far below the deck level the origin of a concrete panel stands, per unit of scale, in metres. Measured in
/// the game with `panel_concrete_1` and `_2` (a 6.0 x 3.0 x 0.25 m slab): an origin that low sits flush with the
/// deck; the catalog's own figure for the top of the slab is 0.14 m. The panels were verified flush and carrying at
/// scales 1.0, 1.67 and 2.0.
pub const PANEL_ORIGIN_BELOW_DECK_M: f64 = 0.12;

/// The height of the origin of a panel of `scale` whose deck is at `deck_level`.
#[must_use]
pub fn panel_object_height(deck_level: f64, scale: f64) -> f64 {
    deck_level - PANEL_ORIGIN_BELOW_DECK_M * scale
}

/// The height of a bridge model's origin when its deck is at `deck_level`: bridges are rigid objects
/// whose height is the deck level less the height of the deck above the model's origin, which grows with
/// the object's `scale`.
#[must_use]
pub fn bridge_object_height(deck_level: f64, model: &BridgeModel, scale: f64) -> f64 {
    deck_level - scale * model.deck_height
}
