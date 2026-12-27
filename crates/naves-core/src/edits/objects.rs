// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! `edits/objects.toml`: the models the user placed, the edits of generated objects, the bridges a model replaced and
//! the buildings the user wants back.
//!
//! Positions are WGS84 degrees `(lat, lon)`, rotations are degrees clockwise from north as the editor shows
//! them, and scales are multipliers. The file is untrusted input: [`ObjectEdits::parse`] checks every count,
//! length and number before anything uses it, and every model path goes through [`check_model_path`], which
//! only accepts a relative path that can never leave the game's addon folder. Models, object edits, bridge
//! replacements and wishes for buildings share one id counter (`next_id`).

use std::collections::BTreeSet;
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::ways::{check_position, invalid};
use super::{By, EditsError, ElementId};
use crate::buildings::BuildingId;
use crate::heightmap::MapGeo;
use crate::objects::{ObjectId, Override, Overrides, PinnedEdit};

/// Most placed models in one file.
pub const MAX_MODELS: usize = 20_000;
/// Most edits of generated objects in one file.
pub const MAX_OBJECT_EDITS: usize = 20_000;
/// Most bridge replacements in one file.
pub const MAX_BRIDGES: usize = 2_000;
/// Most ways of one bridge replacement.
pub const MAX_BRIDGE_WAYS: usize = 16;
/// Longest model path, in bytes.
pub const MAX_MODEL_PATH: usize = 256;
/// The scale of a placed model.
pub const MODEL_SCALE: RangeInclusive<f64> = 0.1..=10.0;
/// The scale an older file gave a bridge replacement: the field is read and ignored, and this is the range it has to be
/// in so that a value that never was a scale is still an error.
const LEGACY_BRIDGE_SCALE: RangeInclusive<f64> = 0.5..=2.0;
/// The rotation of a placed model or a bridge replacement, in degrees.
const YAW_DEG: RangeInclusive<f64> = -360.0..=720.0;
/// The pitch and the roll of a placed model, in degrees.
const TILT_DEG: RangeInclusive<f64> = -180.0..=180.0;
/// How far a placed model or a bridge replacement may sit above or below the ground it is put on.
const OFFSET_M: RangeInclusive<f64> = -100.0..=100.0;
/// Two bridge replacements closer than this are the same span.
const SAME_SPAN_M: f64 = 1.0;
/// Metres per degree of latitude, for telling two positions apart. A flat approximation is enough for that.
const METRES_PER_DEGREE: f64 = 111_320.0;

const EDITS_DIR: &str = "edits";
const OBJECTS_FILE: &str = "objects.toml";

/// Why a model path cannot be used.
///
/// One check for every model path in a project file, so that a path that reaches the world file can never
/// leave the folder it is joined to. The path is relative, 1 to [`MAX_MODEL_PATH`] bytes, printable ASCII, and
/// uses `/` or `\` as its separator.
///
/// # Errors
/// The problem, as a text for the error of the calling file.
pub fn check_model_path(path: &str) -> Result<(), &'static str> {
    if path.is_empty() {
        return Err("an empty path");
    }
    if path.len() > MAX_MODEL_PATH {
        return Err("a path longer than 256 bytes");
    }
    if !path.bytes().all(|b| (0x20..=0x7e).contains(&b)) {
        return Err("a path with characters that are not printable ASCII");
    }
    // The path is not empty, so there is a first byte.
    if path.starts_with(['/', '\\']) {
        return Err("an absolute path");
    }
    if path.as_bytes().get(1) == Some(&b':') {
        return Err("a path with a drive letter");
    }
    for part in path.split(['/', '\\']) {
        match part {
            "" => return Err("an empty part of the path"),
            ".." => return Err("a parent part of the path"),
            _ => {}
        }
    }
    Ok(())
}

/// How high a placed model stands.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HeightMode {
    /// On the ground, as the terrain turns out there.
    #[default]
    Ground,
    /// Above (or below) the ground, in real metres.
    Offset(f64),
}

/// Whether the ground is shaped to what was placed there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Earthwork {
    /// The ground is shaped to the model (the default for road pieces and bridges).
    #[default]
    Fit,
    /// The model stands on the ground as it is.
    None,
}

fn one() -> f64 {
    1.0
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "the signature serde's skip_serializing_if asks for"
)]
fn is_zero(v: &f64) -> bool {
    *v == 0.0
}

/// A model the user placed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlacedModel {
    /// The id, from the file's `next_id`.
    pub id: u64,
    /// Model path.
    pub model: String,
    /// Where it stands, `(lat, lon)`.
    pub at: (f64, f64),
    /// Rotation in degrees clockwise from north.
    pub yaw_deg: f64,
    /// Pitch in degrees, nose up; 0 for upright. Houses, road parts, junctions, bridges and panels are built upright.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub pitch_deg: f64,
    /// Roll in degrees, right side down.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub roll_deg: f64,
    /// Uniform scale of the model.
    #[serde(default = "one")]
    pub scale: f64,
    /// How high it stands.
    #[serde(default)]
    pub height: HeightMode,
    /// Whether the ground is shaped to it; left out for the default of the kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub earthwork: Option<Earthwork>,
    /// Who placed it.
    #[serde(default)]
    pub by: By,
}

/// A [`PlacedModel`] that has no id yet.
#[derive(Debug, Clone, PartialEq)]
pub struct NewModel {
    /// Model path.
    pub model: String,
    /// Where it stands, `(lat, lon)`.
    pub at: (f64, f64),
    /// Rotation in degrees clockwise from north; the operations store it in `0..360`.
    pub yaw_deg: f64,
    /// Pitch in degrees, nose up; 0 for upright. Houses, road parts, junctions, bridges and panels are built upright.
    pub pitch_deg: f64,
    /// Roll in degrees, right side down.
    pub roll_deg: f64,
    /// Uniform scale of the model.
    pub scale: f64,
    /// How high it stands.
    pub height: HeightMode,
    /// Whether the ground is shaped to it; `None` for the default of the kind.
    pub earthwork: Option<Earthwork>,
    /// Who placed it.
    pub by: By,
}

impl PlacedModel {
    /// The model `new` with the id `id`.
    #[must_use]
    pub fn from_new(id: u64, new: NewModel) -> PlacedModel {
        PlacedModel {
            id,
            model: new.model,
            at: new.at,
            yaw_deg: normalise_yaw(new.yaw_deg),
            pitch_deg: new.pitch_deg,
            roll_deg: new.roll_deg,
            scale: new.scale,
            height: new.height,
            earthwork: new.earthwork,
            by: new.by,
        }
    }
}

/// What the user did to a generated object.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ObjectAction {
    /// Put somewhere else.
    Moved {
        /// The new position, `(lat, lon)`.
        at: (f64, f64),
        /// The new rotation in degrees clockwise from north.
        yaw_deg: f64,
    },
    /// Taken away.
    Deleted,
    /// Another model in its place.
    Replaced {
        /// The new model path.
        model: String,
    },
}

/// An edit of a generated object, and the object it was made for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObjectEdit {
    /// The id, from the file's `next_id`.
    pub id: u64,
    /// The object the edit is about.
    pub object: ObjectId,
    /// The model that object had when the edit was made.
    pub generated_model: String,
    /// Where that object was, `(lat, lon)`.
    pub generated_at: (f64, f64),
    /// How that object was turned, in degrees clockwise from north.
    #[serde(default)]
    pub generated_yaw_deg: f64,
    /// What was done.
    pub edit: ObjectAction,
    /// Who made the edit.
    #[serde(default)]
    pub by: By,
}

/// An [`ObjectEdit`] that has no id yet.
#[derive(Debug, Clone, PartialEq)]
pub struct NewObjectEdit {
    /// The object the edit is about.
    pub object: ObjectId,
    /// The model that object had when the edit was made.
    pub generated_model: String,
    /// Where that object was, `(lat, lon)`.
    pub generated_at: (f64, f64),
    /// How that object was turned, in degrees clockwise from north.
    pub generated_yaw_deg: f64,
    /// What was done.
    pub edit: ObjectAction,
    /// Who made the edit.
    pub by: By,
}

impl ObjectEdit {
    /// The edit `new` with the id `id`.
    #[must_use]
    pub fn from_new(id: u64, new: NewObjectEdit) -> ObjectEdit {
        ObjectEdit {
            id,
            object: new.object,
            generated_model: new.generated_model,
            generated_at: new.generated_at,
            generated_yaw_deg: new.generated_yaw_deg,
            edit: normalise_action(new.edit),
            by: new.by,
        }
    }
}

/// A bridge the user replaced by a model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BridgeReplacement {
    /// The id, from the file's `next_id`.
    pub id: u64,
    /// Where the span is, `(lat, lon)`.
    pub at: (f64, f64),
    /// The ways of the span, as the build has them.
    pub ways: Vec<ElementId>,
    /// The model that replaces the bridge.
    pub model: String,
    /// The uniform scale an older file gave the model, read so that the file still loads and **ignored**: a bridge
    /// replacement stands at the model's own size. It is checked when the file is read and never written.
    #[serde(default, skip_serializing)]
    pub scale: Option<f64>,
    /// Rotation in degrees clockwise from north; left out to follow the span.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub yaw_deg: Option<f64>,
    /// How far above (or below) the deck the model stands, in real metres.
    #[serde(default)]
    pub offset_m: f64,
    /// Whether the ground is shaped to it.
    #[serde(default)]
    pub earthwork: Earthwork,
    /// Who replaced it.
    #[serde(default)]
    pub by: By,
}

/// A [`BridgeReplacement`] that has no id yet.
#[derive(Debug, Clone, PartialEq)]
pub struct NewBridge {
    /// Where the span is, `(lat, lon)`.
    pub at: (f64, f64),
    /// The ways of the span.
    pub ways: Vec<ElementId>,
    /// The model that replaces the bridge.
    pub model: String,
    /// Rotation in degrees clockwise from north; `None` to follow the span.
    pub yaw_deg: Option<f64>,
    /// How far above (or below) the deck the model stands, in real metres.
    pub offset_m: f64,
    /// Whether the ground is shaped to it.
    pub earthwork: Earthwork,
    /// Who replaced it.
    pub by: By,
}

impl BridgeReplacement {
    /// The replacement `new` with the id `id`.
    #[must_use]
    pub fn from_new(id: u64, new: NewBridge) -> BridgeReplacement {
        BridgeReplacement {
            id,
            at: new.at,
            ways: new.ways,
            model: new.model,
            // a scale an older file gave is dropped here: the model stands at its own size
            scale: None,
            yaw_deg: new.yaw_deg.map(normalise_yaw),
            offset_m: new.offset_m,
            earthwork: new.earthwork,
            by: new.by,
        }
    }
}

/// A building of OpenStreetMap the user wants back that the plan dropped (`[[wanted]]`).
///
/// The entry names the building and nothing else: it has no place and no model of its own, as both come from the plan
/// again. An edit of the same building is what counts, not the wish.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Wanted {
    /// The id, from the file's `next_id`.
    pub id: u64,
    /// The object of the building: `building/way/<n>/0` or `building/relation/<n>/0`.
    pub object: ObjectId,
    /// Who asked for it.
    #[serde(default)]
    pub by: By,
}

/// The content of `edits/objects.toml`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ObjectEdits {
    /// File format version; 1.
    pub format: u32,
    /// The id the next entry gets; greater than every id in the file.
    pub next_id: u64,
    /// Placed models (`[[model]]`).
    #[serde(rename = "model")]
    pub models: Vec<PlacedModel>,
    /// Edits of generated objects (`[[object]]`).
    #[serde(rename = "object")]
    pub objects: Vec<ObjectEdit>,
    /// Bridge replacements (`[[bridge]]`).
    #[serde(rename = "bridge")]
    pub bridges: Vec<BridgeReplacement>,
    /// Buildings wanted back (`[[wanted]]`); left out of the file when there is none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub wanted: Vec<Wanted>,
}

impl Default for ObjectEdits {
    fn default() -> Self {
        ObjectEdits {
            format: 1,
            next_id: 1,
            models: Vec::new(),
            objects: Vec::new(),
            bridges: Vec::new(),
            wanted: Vec::new(),
        }
    }
}

/// A rotation in degrees, in `0..360`.
///
/// `rem_euclid` returns `360.0` for a tiny negative value, which is not in the range the operations promise.
fn normalise_yaw(deg: f64) -> f64 {
    let turned = deg.rem_euclid(360.0);
    if turned >= 360.0 { 0.0 } else { turned }
}

fn normalise_action(action: ObjectAction) -> ObjectAction {
    match action {
        ObjectAction::Moved { at, yaw_deg } => ObjectAction::Moved {
            at,
            yaw_deg: normalise_yaw(yaw_deg),
        },
        other => other,
    }
}

/// Metres between two `(lat, lon)` positions, near enough to tell two entries apart: a flat approximation
/// with the longitude squeezed by the cosine of the latitude.
fn metres_between(a: (f64, f64), b: (f64, f64)) -> f64 {
    let middle = f64::midpoint(a.0, b.0);
    let north = (a.0 - b.0) * METRES_PER_DEGREE;
    let east = (a.1 - b.1) * METRES_PER_DEGREE * middle.to_radians().cos();
    north.hypot(east)
}

fn check_range(
    what: &str,
    value: f64,
    range: &RangeInclusive<f64>,
    problem: &'static str,
) -> Result<(), EditsError> {
    // `contains` is false for NaN, so a NaN is refused here too.
    if range.contains(&value) {
        Ok(())
    } else {
        Err(invalid(what, problem))
    }
}

fn check_path(what: &str, path: &str) -> Result<(), EditsError> {
    check_model_path(path).map_err(|problem| invalid(what, problem))
}

fn check_position_at(what: &str, at: (f64, f64)) -> Result<(), EditsError> {
    check_position(what, at.0, at.1)
}

fn check_yaw(what: &str, yaw_deg: f64) -> Result<(), EditsError> {
    check_range(
        what,
        yaw_deg,
        &YAW_DEG,
        "the rotation is outside -360..720 degrees",
    )
}

fn check_model_fields(what: &str, m: &NewModel) -> Result<(), EditsError> {
    check_path(what, &m.model)?;
    check_position_at(what, m.at)?;
    check_yaw(what, m.yaw_deg)?;
    check_range(
        what,
        m.pitch_deg,
        &TILT_DEG,
        "pitch_deg is outside -180..180 degrees",
    )?;
    check_range(
        what,
        m.roll_deg,
        &TILT_DEG,
        "roll_deg is outside -180..180 degrees",
    )?;
    check_range(what, m.scale, &MODEL_SCALE, "the scale is outside 0.1..10")?;
    if let HeightMode::Offset(metres) = m.height {
        check_range(
            what,
            metres,
            &OFFSET_M,
            "the height offset is outside -100..100 m",
        )?;
    }
    Ok(())
}

fn check_object_fields(what: &str, e: &NewObjectEdit) -> Result<(), EditsError> {
    check_path(what, &e.generated_model)?;
    check_position_at(what, e.generated_at)?;
    check_yaw(what, e.generated_yaw_deg)?;
    match &e.edit {
        ObjectAction::Moved { at, yaw_deg } => {
            check_position_at(what, *at)?;
            check_yaw(what, *yaw_deg)
        }
        ObjectAction::Deleted => Ok(()),
        ObjectAction::Replaced { model } => check_path(what, model),
    }
}

fn check_bridge_fields(what: &str, b: &NewBridge) -> Result<(), EditsError> {
    check_path(what, &b.model)?;
    check_position_at(what, b.at)?;
    // The count is checked before any per-way work.
    if b.ways.is_empty() {
        return Err(invalid(what, "a bridge needs at least one way"));
    }
    if b.ways.len() > MAX_BRIDGE_WAYS {
        return Err(invalid(what, "too many ways for one bridge"));
    }
    for &way in &b.ways {
        if way.raw().is_none() {
            return Err(invalid(what, "a way id cannot be used"));
        }
    }
    if let Some(yaw_deg) = b.yaw_deg {
        check_yaw(what, yaw_deg)?;
    }
    check_range(
        what,
        b.offset_m,
        &OFFSET_M,
        "the height offset is outside -100..100 m",
    )
}

fn new_model_of(m: &PlacedModel) -> NewModel {
    NewModel {
        model: m.model.clone(),
        at: m.at,
        yaw_deg: m.yaw_deg,
        pitch_deg: m.pitch_deg,
        roll_deg: m.roll_deg,
        scale: m.scale,
        height: m.height,
        earthwork: m.earthwork,
        by: m.by,
    }
}

fn new_object_of(e: &ObjectEdit) -> NewObjectEdit {
    NewObjectEdit {
        object: e.object.clone(),
        generated_model: e.generated_model.clone(),
        generated_at: e.generated_at,
        generated_yaw_deg: e.generated_yaw_deg,
        edit: e.edit.clone(),
        by: e.by,
    }
}

fn new_bridge_of(b: &BridgeReplacement) -> NewBridge {
    NewBridge {
        at: b.at,
        ways: b.ways.clone(),
        model: b.model.clone(),
        yaw_deg: b.yaw_deg,
        offset_m: b.offset_m,
        earthwork: b.earthwork,
        by: b.by,
    }
}

impl ObjectEdits {
    /// Reads the file's text and checks it.
    ///
    /// # Errors
    /// [`EditsError::Parse`] for damaged TOML, [`EditsError::Invalid`] for content that cannot be used.
    pub fn parse(text: &str) -> Result<ObjectEdits, EditsError> {
        let edits: ObjectEdits = toml::from_str(text)?;
        edits.validate()?;
        Ok(edits)
    }

    /// Checks everything [`ObjectEdits::parse`] checks.
    ///
    /// # Errors
    /// [`EditsError::Invalid`] naming the element and the problem.
    pub fn validate(&self) -> Result<(), EditsError> {
        if self.format != 1 {
            return Err(invalid("file", "format must be 1"));
        }
        if self.models.len() > MAX_MODELS {
            return Err(invalid("file", "too many placed models"));
        }
        if self.objects.len() > MAX_OBJECT_EDITS {
            return Err(invalid("file", "too many object edits"));
        }
        if self.bridges.len() > MAX_BRIDGES {
            return Err(invalid("file", "too many bridge replacements"));
        }
        if self.wanted.len() > MAX_OBJECT_EDITS {
            return Err(invalid("file", "too many wanted buildings"));
        }
        let mut ids = BTreeSet::new();
        for model in &self.models {
            let what = format!("model {}", model.id);
            if model.id == 0 || model.id >= self.next_id {
                return Err(invalid(&what, "id is not below next_id"));
            }
            if !ids.insert(model.id) {
                return Err(invalid(&what, "id is used twice"));
            }
            check_model_fields(&what, &new_model_of(model))?;
        }
        for edit in &self.objects {
            let what = format!("object {}", edit.id);
            if edit.id == 0 || edit.id >= self.next_id {
                return Err(invalid(&what, "id is not below next_id"));
            }
            if !ids.insert(edit.id) {
                return Err(invalid(&what, "id is used twice"));
            }
            check_object_fields(&what, &new_object_of(edit))?;
        }
        for bridge in &self.bridges {
            let what = format!("bridge {}", bridge.id);
            if bridge.id == 0 || bridge.id >= self.next_id {
                return Err(invalid(&what, "id is not below next_id"));
            }
            if !ids.insert(bridge.id) {
                return Err(invalid(&what, "id is used twice"));
            }
            check_bridge_fields(&what, &new_bridge_of(bridge))?;
            // the scale of an older file is not used, but a value that never was a scale is still an error
            if let Some(scale) = bridge.scale {
                check_range(
                    &what,
                    scale,
                    &LEGACY_BRIDGE_SCALE,
                    "the scale is outside 0.5..2.0",
                )?;
            }
        }
        let mut buildings = BTreeSet::new();
        for wanted in &self.wanted {
            let what = format!("wanted {}", wanted.id);
            if wanted.id == 0 || wanted.id >= self.next_id {
                return Err(invalid(&what, "id is not below next_id"));
            }
            if !ids.insert(wanted.id) {
                return Err(invalid(&what, "id is used twice"));
            }
            let Some(building) = BuildingId::of(&wanted.object) else {
                return Err(invalid(&what, "the object is not a building"));
            };
            if !buildings.insert(building) {
                return Err(invalid(&what, "this building is wanted twice"));
            }
        }
        Ok(())
    }

    fn path(project_dir: &Path) -> PathBuf {
        project_dir.join(EDITS_DIR).join(OBJECTS_FILE)
    }

    /// Reads `edits/objects.toml` below `project_dir`; a missing file is the empty edit set.
    ///
    /// # Errors
    /// [`EditsError`] if the file exists but cannot be read, is damaged, or cannot be used.
    pub fn load(project_dir: &Path) -> Result<ObjectEdits, EditsError> {
        let path = Self::path(project_dir);
        match std::fs::read_to_string(&path) {
            Ok(text) => Self::parse(&text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(ObjectEdits::default()),
            Err(source) => Err(EditsError::Io { path, source }),
        }
    }

    /// Checks and writes `edits/objects.toml` below `project_dir`, atomically.
    ///
    /// # Errors
    /// [`EditsError`] if an edit cannot be used or the file cannot be written.
    pub fn save(&self, project_dir: &Path) -> Result<(), EditsError> {
        self.validate()?;
        let path = Self::path(project_dir);
        let folder = project_dir.join(EDITS_DIR);
        let io = |path: &Path| {
            let path = path.to_path_buf();
            move |source| EditsError::Io { path, source }
        };
        std::fs::create_dir_all(&folder).map_err(io(&folder))?;
        let text = toml::to_string_pretty(self)?;
        let temp = tempfile::NamedTempFile::new_in(&folder).map_err(io(&folder))?;
        std::fs::write(temp.path(), text).map_err(io(temp.path()))?;
        temp.persist(&path).map_err(|e| io(&path)(e.error))?;
        Ok(())
    }

    fn take_id(&mut self, what: &str) -> Result<u64, EditsError> {
        let id = self.next_id;
        self.next_id = id
            .checked_add(1)
            .ok_or_else(|| invalid(what, "no id left"))?;
        Ok(id)
    }

    /// Adds a placed model and returns its id.
    ///
    /// # Errors
    /// [`EditsError::Invalid`] if the model cannot be used or there are too many; the set is unchanged.
    pub fn add_model(&mut self, new: NewModel) -> Result<u64, EditsError> {
        let what = "new model";
        check_model_fields(what, &new)?;
        if self.models.len() >= MAX_MODELS {
            return Err(invalid(what, "too many placed models"));
        }
        let id = self.take_id(what)?;
        self.models.push(PlacedModel::from_new(id, new));
        Ok(id)
    }

    /// Replaces the placed model `id` by `new`; the id and the place in the order stay.
    ///
    /// # Errors
    /// [`EditsError::Invalid`] if there is no such model or the new one cannot be used; the set is unchanged.
    pub fn replace_model(&mut self, id: u64, new: NewModel) -> Result<(), EditsError> {
        let what = format!("model {id}");
        check_model_fields(&what, &new)?;
        let slot = self
            .models
            .iter_mut()
            .find(|m| m.id == id)
            .ok_or_else(|| invalid(&what, "unknown model"))?;
        *slot = PlacedModel::from_new(id, new);
        Ok(())
    }

    /// The heading, in degrees, that a move of `object` without a turn saves where the object has an edit: the one of
    /// the move there is, else (a replacement or a deletion) the one of the pinned object. The last build's object is
    /// not asked: it may be from before the edit, or have turned by itself (a moved power pole faces its lines), which
    /// is no turn by the user. `None` without an edit.
    #[must_use]
    pub fn kept_yaw_deg(&self, object: &ObjectId) -> Option<f64> {
        let entry = self.objects.iter().find(|entry| entry.object == *object)?;
        Some(match entry.edit {
            ObjectAction::Moved { yaw_deg, .. } => yaw_deg,
            _ => entry.generated_yaw_deg,
        })
    }

    /// Stores an edit of a generated object and returns its id.
    ///
    /// There is one entry per object: an existing entry for the same object is replaced and keeps its id.
    ///
    /// # Errors
    /// [`EditsError::Invalid`] if the edit cannot be used or there are too many; the set is unchanged.
    pub fn set_object_edit(&mut self, new: NewObjectEdit) -> Result<u64, EditsError> {
        let what = "new object edit";
        check_object_fields(what, &new)?;
        if let Some(slot) = self.objects.iter_mut().find(|e| e.object == new.object) {
            let id = slot.id;
            *slot = ObjectEdit::from_new(id, new);
            return Ok(id);
        }
        if self.objects.len() >= MAX_OBJECT_EDITS {
            return Err(invalid(what, "too many object edits"));
        }
        let id = self.take_id(what)?;
        self.objects.push(ObjectEdit::from_new(id, new));
        Ok(id)
    }

    /// Stores a bridge replacement and returns its id.
    ///
    /// There is one entry per span: an existing entry within a metre of `at` that shares a way is replaced and
    /// keeps its id.
    ///
    /// # Errors
    /// [`EditsError::Invalid`] if the replacement cannot be used or there are too many; the set is unchanged.
    pub fn set_bridge(&mut self, new: NewBridge) -> Result<u64, EditsError> {
        let what = "new bridge replacement";
        check_bridge_fields(what, &new)?;
        let same_span = |b: &BridgeReplacement| {
            metres_between(b.at, new.at) <= SAME_SPAN_M
                && b.ways.iter().any(|way| new.ways.contains(way))
        };
        if let Some(slot) = self.bridges.iter_mut().find(|b| same_span(b)) {
            let id = slot.id;
            *slot = BridgeReplacement::from_new(id, new);
            return Ok(id);
        }
        if self.bridges.len() >= MAX_BRIDGES {
            return Err(invalid(what, "too many bridge replacements"));
        }
        let id = self.take_id(what)?;
        self.bridges.push(BridgeReplacement::from_new(id, new));
        Ok(id)
    }

    /// Asks for the building `object` to be placed again and returns the id of its entry.
    ///
    /// There is one entry per building: a wish for a building that is wanted already keeps the entry's id and the
    /// newer [`Wanted::by`]. Nothing else says where it stands or what it stands as: the plan decides that again, and
    /// an edit of the same building is what counts, not the wish.
    ///
    /// # Errors
    /// [`EditsError::Invalid`] if `object` is not the object of a building (see [`BuildingId`]) or there are too many
    /// wishes; the set is unchanged.
    pub fn set_wanted(&mut self, object: ObjectId, by: By) -> Result<u64, EditsError> {
        let what = "new wanted building";
        if BuildingId::of(&object).is_none() {
            return Err(invalid(what, "the object is not a building"));
        }
        if let Some(slot) = self.wanted.iter_mut().find(|w| w.object == object) {
            let id = slot.id;
            slot.by = by;
            return Ok(id);
        }
        if self.wanted.len() >= MAX_OBJECT_EDITS {
            return Err(invalid(what, "too many wanted buildings"));
        }
        let id = self.take_id(what)?;
        self.wanted.push(Wanted { id, object, by });
        Ok(id)
    }

    /// Deletes the placed model, object edit, bridge replacement or wish for a building with this id.
    ///
    /// # Errors
    /// [`EditsError::Invalid`] if there is none.
    pub fn delete(&mut self, id: u64) -> Result<(), EditsError> {
        if let Some(index) = self.models.iter().position(|m| m.id == id) {
            self.models.remove(index);
            return Ok(());
        }
        if let Some(index) = self.objects.iter().position(|e| e.id == id) {
            self.objects.remove(index);
            return Ok(());
        }
        if let Some(index) = self.bridges.iter().position(|b| b.id == id) {
            self.bridges.remove(index);
            return Ok(());
        }
        if let Some(index) = self.wanted.iter().position(|w| w.id == id) {
            self.wanted.remove(index);
            return Ok(());
        }
        Err(invalid(
            &format!("element {id}"),
            "unknown model, object edit, bridge replacement or wanted building",
        ))
    }

    /// Drops the edit of `object`, back to what the build generates; `false` if there was none.
    pub fn reset_object(&mut self, object: &ObjectId) -> bool {
        let before = self.objects.len();
        self.objects.retain(|e| &e.object != object);
        before != self.objects.len()
    }

    /// The edits of generated objects as `edits/overrides.toml` has them, in map metres and radians, for the build:
    /// the edits, and the entries whose position cannot be projected with the `(lat, lon)` that fails. Those are
    /// kept in the file and are not applied.
    #[must_use]
    #[expect(
        clippy::type_complexity,
        reason = "the pair is what the build needs: the edits, and the entries it cannot place"
    )]
    pub fn to_overrides(&self, frame: &MapGeo) -> (Overrides, Vec<(u64, (f64, f64))>) {
        let mut overrides = Overrides::default();
        let mut unprojected = Vec::new();
        for entry in &self.objects {
            let edit = match &entry.edit {
                ObjectAction::Moved { at, yaw_deg } => {
                    let Ok((x, y)) = frame.to_map(at.0, at.1) else {
                        unprojected.push((entry.id, *at));
                        continue;
                    };
                    Override::Moved {
                        x,
                        y,
                        yaw: yaw_deg.to_radians(),
                    }
                }
                ObjectAction::Deleted => Override::Deleted,
                ObjectAction::Replaced { model } => Override::Replaced {
                    model: model.clone(),
                },
            };
            let Ok((x, y)) = frame.to_map(entry.generated_at.0, entry.generated_at.1) else {
                unprojected.push((entry.id, entry.generated_at));
                continue;
            };
            overrides.edits.push(PinnedEdit {
                id: entry.object.clone(),
                generated_model: entry.generated_model.clone(),
                generated_at: (x, y),
                generated_yaw: entry.generated_yaw_deg.to_radians(),
                edit,
            });
        }
        (overrides, unprojected)
    }

    /// The edits of `old` as entries of this file, in latitude and longitude and in degrees, as the user made them.
    ///
    /// # Errors
    /// [`EditsError::Invalid`] for an edit whose position cannot be projected: it cannot be written in degrees.
    pub fn from_overrides(
        old: &Overrides,
        frame: &MapGeo,
    ) -> Result<Vec<NewObjectEdit>, EditsError> {
        let mut edits = Vec::with_capacity(old.edits.len());
        for entry in &old.edits {
            let what = format!("object {}", entry.id);
            let project = |x: f64, y: f64| {
                frame
                    .to_geo(x, y)
                    .map_err(|_| invalid(&what, "the position cannot be projected"))
            };
            let (lat, lon) = project(entry.generated_at.0, entry.generated_at.1)?;
            let edit = match &entry.edit {
                Override::Moved { x, y, yaw } => ObjectAction::Moved {
                    at: project(*x, *y)?,
                    yaw_deg: yaw.to_degrees(),
                },
                Override::Deleted => ObjectAction::Deleted,
                Override::Replaced { model } => ObjectAction::Replaced {
                    model: model.clone(),
                },
            };
            edits.push(NewObjectEdit {
                object: entry.id.clone(),
                generated_model: entry.generated_model.clone(),
                generated_at: (lat, lon),
                generated_yaw_deg: entry.generated_yaw.to_degrees(),
                edit,
                by: By::User,
            });
        }
        Ok(edits)
    }

    /// Moves the edits of `old` over into this set and returns how many were added: an edit of an object this set
    /// already edits is left out, because what is here is newer.
    ///
    /// # Errors
    /// [`EditsError`] as [`ObjectEdits::from_overrides`] and [`ObjectEdits::set_object_edit`]; the set is unchanged
    /// then.
    pub fn migrate(&mut self, old: &Overrides, frame: &MapGeo) -> Result<usize, EditsError> {
        let mut work = self.clone();
        let mut added = 0;
        for new in Self::from_overrides(old, frame)? {
            if work.objects.iter().any(|e| e.object == new.object) {
                continue;
            }
            work.set_object_edit(new)?;
            added += 1;
        }
        *self = work;
        Ok(added)
    }
}
