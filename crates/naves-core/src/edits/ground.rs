// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! `edits/ground.toml`: the ground classes and soft edges the user painted.
//!
//! Positions are WGS84 degrees `(lat, lon)`; `radius_m` is real metres (the build scales it by the project's
//! scale, as it does for a brush stroke in `edits/terrain.toml`) and `edge_m` is map metres, as `[ground]
//! edge_m` is. An edit sets the class, the edge or both; `"auto"` puts back what the build and the project
//! decided. Strokes and areas share one id counter (`next_id`) and apply in ascending id order, later winning.
//! The file is untrusted input: [`GroundEdits::parse`] checks every count, length and number before anything
//! uses it.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde::de::{self, Deserializer, Visitor};
use serde::{Deserialize, Serialize, Serializer};

use super::terrain::{
    MAX_SHAPE_POINTS, MAX_SHAPES, MAX_STROKE_POINTS, MAX_STROKES, RADIUS_M, check_points,
    check_range,
};
use super::ways::invalid;
use super::{By, EditsError};
use crate::project::EDGE_M;
use crate::surface::SurfaceClass;

const EDITS_DIR: &str = "edits";
/// The name of the file in the project's `edits` folder.
pub const GROUND_FILE: &str = "ground.toml";
/// The word that puts a class or an edge back to what it was.
const AUTO: &str = "auto";

/// The class an edit paints.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClassSet {
    /// A ground class.
    Class(SurfaceClass),
    /// The class the cell had before the edits: the eraser.
    Auto,
}

impl Serialize for ClassSet {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(match *self {
            ClassSet::Class(class) => class.id(),
            ClassSet::Auto => AUTO,
        })
    }
}

impl<'de> Deserialize<'de> for ClassSet {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<ClassSet, D::Error> {
        deserializer.deserialize_str(ClassVisitor)
    }
}

/// Reads a class id or `"auto"`.
struct ClassVisitor;

impl Visitor<'_> for ClassVisitor {
    type Value = ClassSet;

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("a ground class id or \"auto\"")
    }

    fn visit_str<E: de::Error>(self, value: &str) -> Result<ClassSet, E> {
        if value == AUTO {
            return Ok(ClassSet::Auto);
        }
        SurfaceClass::from_id(value)
            .map(ClassSet::Class)
            .ok_or_else(|| E::custom(format_args!("`{value}` is no ground class id or \"auto\"")))
    }
}

/// The width of the soft edge an edit sets, in map metres.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EdgeSet {
    /// A width in map metres, 0 to 32.
    Metres(f64),
    /// The width the cell had before the edits: the project's `[ground] edge_m`.
    Auto,
}

impl Serialize for EdgeSet {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match *self {
            EdgeSet::Metres(metres) => serializer.serialize_f64(metres),
            EdgeSet::Auto => serializer.serialize_str(AUTO),
        }
    }
}

impl<'de> Deserialize<'de> for EdgeSet {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<EdgeSet, D::Error> {
        deserializer.deserialize_any(EdgeVisitor)
    }
}

/// Reads a number of map metres or `"auto"`.
struct EdgeVisitor;

impl Visitor<'_> for EdgeVisitor {
    type Value = EdgeSet;

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("a width in map metres or \"auto\"")
    }

    fn visit_f64<E: de::Error>(self, value: f64) -> Result<EdgeSet, E> {
        Ok(EdgeSet::Metres(value))
    }

    fn visit_i64<E: de::Error>(self, value: i64) -> Result<EdgeSet, E> {
        Ok(EdgeSet::Metres(integer_metres(value)))
    }

    fn visit_u64<E: de::Error>(self, value: u64) -> Result<EdgeSet, E> {
        Ok(EdgeSet::Metres(
            i64::try_from(value).map_or(f64::INFINITY, integer_metres),
        ))
    }

    fn visit_str<E: de::Error>(self, value: &str) -> Result<EdgeSet, E> {
        if value == AUTO {
            return Ok(EdgeSet::Auto);
        }
        Err(E::custom(format_args!(
            "`{value}` is no width in map metres or \"auto\""
        )))
    }
}

/// A width the file wrote as an integer; one beyond an `i64` is out of range, not wrapped.
fn integer_metres(value: i64) -> f64 {
    #[expect(
        clippy::cast_precision_loss,
        reason = "a width that large is out of range and refused by the check"
    )]
    let metres = value as f64;
    metres
}

/// A painted stroke: every cell within `radius_m` of the polyline gets the class and the edge it sets.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroundStroke {
    /// The id, from the file's `next_id`.
    pub id: u64,
    /// The path of the brush, `(lat, lon)`.
    pub points: Vec<(f64, f64)>,
    /// Brush radius in real metres.
    pub radius_m: f64,
    /// The class to paint; `"auto"` restores the class the cell had before the edits, absent keeps it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class: Option<ClassSet>,
    /// The edge width in map metres; `"auto"` restores the project's width, absent keeps it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edge_m: Option<EdgeSet>,
    /// Who made the stroke.
    #[serde(default)]
    pub by: By,
}

/// A [`GroundStroke`] that has no id yet.
#[derive(Debug, Clone, PartialEq)]
pub struct NewGroundStroke {
    /// The path of the brush, `(lat, lon)`.
    pub points: Vec<(f64, f64)>,
    /// Brush radius in real metres.
    pub radius_m: f64,
    /// The class to paint; [`ClassSet::Auto`] is the eraser.
    pub class: Option<ClassSet>,
    /// The edge width in map metres; [`EdgeSet::Auto`] restores the project's width.
    pub edge_m: Option<EdgeSet>,
    /// Who made the stroke.
    pub by: By,
}

impl GroundStroke {
    /// The stroke `new` with the id `id`.
    #[must_use]
    pub fn from_new(id: u64, new: NewGroundStroke) -> GroundStroke {
        GroundStroke {
            id,
            points: new.points,
            radius_m: new.radius_m,
            class: new.class,
            edge_m: new.edge_m,
            by: new.by,
        }
    }
}

/// A painted area: every cell whose centre lies inside the ring gets the class and the edge it sets.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroundArea {
    /// The id, from the file's `next_id`.
    pub id: u64,
    /// The outline, `(lat, lon)`, not closed (the last point is not the first again).
    pub ring: Vec<(f64, f64)>,
    /// The class to paint; `"auto"` restores the class the cell had before the edits, absent keeps it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class: Option<ClassSet>,
    /// The edge width in map metres; `"auto"` restores the project's width, absent keeps it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edge_m: Option<EdgeSet>,
    /// Who made the area.
    #[serde(default)]
    pub by: By,
}

/// A [`GroundArea`] that has no id yet.
#[derive(Debug, Clone, PartialEq)]
pub struct NewGroundArea {
    /// The outline, `(lat, lon)`, not closed.
    pub ring: Vec<(f64, f64)>,
    /// The class to paint; [`ClassSet::Auto`] is the eraser.
    pub class: Option<ClassSet>,
    /// The edge width in map metres; [`EdgeSet::Auto`] restores the project's width.
    pub edge_m: Option<EdgeSet>,
    /// Who made the area.
    pub by: By,
}

impl GroundArea {
    /// The area `new` with the id `id`.
    #[must_use]
    pub fn from_new(id: u64, new: NewGroundArea) -> GroundArea {
        GroundArea {
            id,
            ring: new.ring,
            class: new.class,
            edge_m: new.edge_m,
            by: new.by,
        }
    }
}

/// One edit of the file, for a replay in ascending id order.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GroundEdit<'a> {
    /// A [`GroundStroke`].
    Stroke(&'a GroundStroke),
    /// A [`GroundArea`].
    Area(&'a GroundArea),
}

impl GroundEdit<'_> {
    /// The id of the stroke or area.
    #[must_use]
    pub fn id(self) -> u64 {
        match self {
            GroundEdit::Stroke(stroke) => stroke.id,
            GroundEdit::Area(area) => area.id,
        }
    }
}

/// The content of `edits/ground.toml`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct GroundEdits {
    /// File format version; 1.
    pub format: u32,
    /// The id the next stroke or area gets; greater than every id in the file.
    pub next_id: u64,
    /// Painted strokes (`[[stroke]]`).
    #[serde(rename = "stroke")]
    pub strokes: Vec<GroundStroke>,
    /// Painted areas (`[[area]]`).
    #[serde(rename = "area")]
    pub areas: Vec<GroundArea>,
}

impl Default for GroundEdits {
    fn default() -> Self {
        GroundEdits {
            format: 1,
            next_id: 1,
            strokes: Vec::new(),
            areas: Vec::new(),
        }
    }
}

/// Checks the class and the edge of an edit, which must set at least one of them.
fn check_set(
    what: &str,
    class: Option<ClassSet>,
    edge_m: Option<EdgeSet>,
) -> Result<(), EditsError> {
    if class.is_none() && edge_m.is_none() {
        return Err(invalid(what, "an edit needs class, edge_m or both"));
    }
    match edge_m {
        Some(EdgeSet::Metres(metres)) => {
            check_range(what, metres, &EDGE_M, "edge is outside 0..32 m")
        }
        Some(EdgeSet::Auto) | None => Ok(()),
    }
}

fn check_stroke_fields(
    what: &str,
    points: &[(f64, f64)],
    radius_m: f64,
    class: Option<ClassSet>,
    edge_m: Option<EdgeSet>,
) -> Result<(), EditsError> {
    check_points(what, points, 1, MAX_STROKE_POINTS, false)?;
    check_range(what, radius_m, &RADIUS_M, "radius is outside 0.5..500 m")?;
    check_set(what, class, edge_m)
}

fn check_area_fields(
    what: &str,
    ring: &[(f64, f64)],
    class: Option<ClassSet>,
    edge_m: Option<EdgeSet>,
) -> Result<(), EditsError> {
    check_points(what, ring, 3, MAX_SHAPE_POINTS, true)?;
    check_set(what, class, edge_m)
}

impl GroundEdits {
    /// Reads the file's text and checks it.
    ///
    /// # Errors
    /// [`EditsError::Parse`] for damaged TOML, [`EditsError::Invalid`] for content that cannot be used.
    pub fn parse(text: &str) -> Result<GroundEdits, EditsError> {
        let edits: GroundEdits = toml::from_str(text)?;
        edits.validate()?;
        Ok(edits)
    }

    /// Checks everything [`GroundEdits::parse`] checks.
    ///
    /// # Errors
    /// [`EditsError::Invalid`] naming the element and the problem.
    pub fn validate(&self) -> Result<(), EditsError> {
        if self.format != 1 {
            return Err(invalid("file", "format must be 1"));
        }
        if self.strokes.len() > MAX_STROKES {
            return Err(invalid("file", "too many strokes"));
        }
        if self.areas.len() > MAX_SHAPES {
            return Err(invalid("file", "too many areas"));
        }
        let mut ids = BTreeSet::new();
        for stroke in &self.strokes {
            let what = format!("stroke {}", stroke.id);
            if stroke.id == 0 || stroke.id >= self.next_id {
                return Err(invalid(&what, "id is not below next_id"));
            }
            if !ids.insert(stroke.id) {
                return Err(invalid(&what, "id is used twice"));
            }
            check_stroke_fields(
                &what,
                &stroke.points,
                stroke.radius_m,
                stroke.class,
                stroke.edge_m,
            )?;
        }
        for area in &self.areas {
            let what = format!("area {}", area.id);
            if area.id == 0 || area.id >= self.next_id {
                return Err(invalid(&what, "id is not below next_id"));
            }
            if !ids.insert(area.id) {
                return Err(invalid(&what, "id is used twice"));
            }
            check_area_fields(&what, &area.ring, area.class, area.edge_m)?;
        }
        Ok(())
    }

    fn path(project_dir: &Path) -> PathBuf {
        project_dir.join(EDITS_DIR).join(GROUND_FILE)
    }

    /// Reads `edits/ground.toml` below `project_dir`; a missing file is no edits at all.
    ///
    /// # Errors
    /// [`EditsError`] if the file exists but cannot be read, is damaged, or cannot be used.
    pub fn load(project_dir: &Path) -> Result<GroundEdits, EditsError> {
        let path = Self::path(project_dir);
        match std::fs::read_to_string(&path) {
            Ok(text) => Self::parse(&text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(GroundEdits::default()),
            Err(source) => Err(EditsError::Io { path, source }),
        }
    }

    /// Checks and writes `edits/ground.toml` below `project_dir`, atomically and in id order.
    ///
    /// # Errors
    /// [`EditsError`] if an edit cannot be used or the file cannot be written.
    pub fn save(&self, project_dir: &Path) -> Result<(), EditsError> {
        self.validate()?;
        let mut sorted = self.clone();
        sorted.strokes.sort_by_key(|stroke| stroke.id);
        sorted.areas.sort_by_key(|area| area.id);
        let path = Self::path(project_dir);
        let folder = project_dir.join(EDITS_DIR);
        let io = |path: &Path| {
            let path = path.to_path_buf();
            move |source| EditsError::Io { path, source }
        };
        std::fs::create_dir_all(&folder).map_err(io(&folder))?;
        let text = toml::to_string_pretty(&sorted)?;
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

    /// Adds a painted stroke and returns its id.
    ///
    /// # Errors
    /// [`EditsError::Invalid`] if the stroke cannot be used or there are too many strokes; the set is
    /// unchanged.
    pub fn add_stroke(&mut self, new: NewGroundStroke) -> Result<u64, EditsError> {
        let what = "new stroke";
        check_stroke_fields(what, &new.points, new.radius_m, new.class, new.edge_m)?;
        if self.strokes.len() >= MAX_STROKES {
            return Err(invalid(what, "too many strokes"));
        }
        let id = self.take_id(what)?;
        self.strokes.push(GroundStroke::from_new(id, new));
        Ok(id)
    }

    /// Adds a painted area and returns its id.
    ///
    /// # Errors
    /// [`EditsError::Invalid`] if the area cannot be used or there are too many areas; the set is unchanged.
    pub fn add_area(&mut self, new: NewGroundArea) -> Result<u64, EditsError> {
        let what = "new area";
        check_area_fields(what, &new.ring, new.class, new.edge_m)?;
        if self.areas.len() >= MAX_SHAPES {
            return Err(invalid(what, "too many areas"));
        }
        let id = self.take_id(what)?;
        self.areas.push(GroundArea::from_new(id, new));
        Ok(id)
    }

    /// Replaces the area `id` by `new`; the id and the place in the order stay.
    ///
    /// # Errors
    /// [`EditsError::Invalid`] if there is no such area or the new one cannot be used; the set is unchanged.
    pub fn replace_area(&mut self, id: u64, new: NewGroundArea) -> Result<(), EditsError> {
        let what = format!("area {id}");
        check_area_fields(&what, &new.ring, new.class, new.edge_m)?;
        let slot = self
            .areas
            .iter_mut()
            .find(|area| area.id == id)
            .ok_or_else(|| invalid(&what, "unknown area"))?;
        *slot = GroundArea::from_new(id, new);
        Ok(())
    }

    /// Deletes the stroke or area with this id.
    ///
    /// # Errors
    /// [`EditsError::Invalid`] if there is none.
    pub fn delete(&mut self, id: u64) -> Result<(), EditsError> {
        if let Some(index) = self.strokes.iter().position(|stroke| stroke.id == id) {
            self.strokes.remove(index);
            return Ok(());
        }
        if let Some(index) = self.areas.iter().position(|area| area.id == id) {
            self.areas.remove(index);
            return Ok(());
        }
        Err(invalid(&format!("element {id}"), "unknown stroke or area"))
    }

    /// Every stroke and area, in ascending id order: the order the edits apply in.
    #[must_use]
    pub fn in_order(&self) -> Vec<GroundEdit<'_>> {
        let mut edits: Vec<GroundEdit<'_>> =
            Vec::with_capacity(self.strokes.len() + self.areas.len());
        edits.extend(self.strokes.iter().map(GroundEdit::Stroke));
        edits.extend(self.areas.iter().map(GroundEdit::Area));
        // stable, so of two equal ids (a file that was not checked) the stroke comes first
        edits.sort_by_key(|edit| edit.id());
        edits
    }
}
