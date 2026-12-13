// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! `edits/terrain.toml`: the brush strokes and earthwork shapes the user made.
//!
//! Positions are WGS84 degrees `(lat, lon)`; heights and sizes are real metres (the build scales them by the
//! project's scale). The file is untrusted input: [`TerrainEdits::parse`] checks every count, length and number
//! before anything uses it. Strokes and shapes share one id counter (`next_id`); within a stage they apply in
//! ascending id order.

use std::collections::BTreeSet;
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::ways::{check_position, invalid};
use super::{By, EditsError, ElementId};

/// Most brush strokes in one file.
pub const MAX_STROKES: usize = 10_000;
/// Most points in one brush stroke.
pub const MAX_STROKE_POINTS: usize = 5_000;
/// Most earthwork shapes in one file.
pub const MAX_SHAPES: usize = 10_000;
/// Most points in the ring or line of one shape.
pub const MAX_SHAPE_POINTS: usize = 2_000;

/// The brush radius a stroke may have, real metres.
pub const RADIUS_M: RangeInclusive<f64> = 0.5..=500.0;
const WIDTH_M: RangeInclusive<f64> = 0.5..=200.0;
const BLEND_M: RangeInclusive<f64> = 0.0..=200.0;
const HEIGHT_M: RangeInclusive<f64> = 0.0..=100.0;
/// The strength of a Raise or Lower stroke, real metres at the centre.
pub const STRENGTH_RAISE_M: RangeInclusive<f64> = 0.01..=50.0;
/// The strength of a Smooth or Flatten stroke, a share.
pub const STRENGTH_FRACTION: RangeInclusive<f64> = 0.01..=1.0;
const OFFSET_M: RangeInclusive<f64> = -500.0..=500.0;
const LEVEL_M: RangeInclusive<f64> = -500.0..=9000.0;

const EDITS_DIR: &str = "edits";
const TERRAIN_FILE: &str = "terrain.toml";

/// When an edit applies: before the roads shape the terrain, or after them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    /// Before the road heights are solved; the roads follow the edited ground.
    #[default]
    Ground,
    /// After the roads; the edit shapes the finished terrain.
    Finish,
}

/// What a brush stroke does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrushTool {
    /// Raises the ground by `strength` metres at the centre.
    Raise,
    /// Lowers the ground by `strength` metres at the centre.
    Lower,
    /// Smooths the ground; `strength` is the share (0.01 to 1) per pass.
    Smooth,
    /// Pulls the ground toward its height before the stroke at the stroke's first point; `strength` is the share
    /// (0.01 to 1).
    Flatten,
}

/// The kind of an earthwork shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShapeKind {
    /// Area levelled to `target`.
    Pad,
    /// Area lowered to `target` (never raises).
    Cut,
    /// Area raised to `target` (never lowers).
    Fill,
    /// Area with a hill of `height_m`.
    Mound,
    /// Area with a hollow of `height_m`.
    Pit,
    /// Line from the height `from` to the height `to`, `width_m` wide.
    Ramp,
    /// Line with a trench of `height_m` depth, `width_m` wide.
    Ditch,
    /// Line with a bank of `height_m`, `width_m` wide.
    Embankment,
    /// Line levelled across its width to `target`, `width_m` wide.
    Terrace,
}

impl ShapeKind {
    /// Whether the shape is a ring (the first five kinds) rather than a line.
    #[must_use]
    pub fn is_area(self) -> bool {
        matches!(
            self,
            ShapeKind::Pad | ShapeKind::Cut | ShapeKind::Fill | ShapeKind::Mound | ShapeKind::Pit
        )
    }
}

/// A height in real metres.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Height {
    /// Relative to the DEM as sampled at the shape's reference point.
    Offset(f64),
    /// Absolute, above the datum of the DEM.
    Level(f64),
}

/// What a shape belongs to; it is removed with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Attached {
    /// A way of `edits/ways.toml`.
    Way(ElementId),
    /// A placed model of `edits/objects.toml`.
    Model(u64),
    /// A bridge replacement of `edits/objects.toml`.
    Bridge(u64),
}

/// Checks an `attached` of a shape: it must name an entry an edit file can give out.
fn check_attached(what: &str, attached: Option<Attached>) -> Result<(), EditsError> {
    match attached {
        Some(Attached::Way(way)) if way.raw().is_none() => {
            Err(invalid(what, "the attached way's id cannot be used"))
        }
        Some(Attached::Model(id) | Attached::Bridge(id)) if id == 0 => {
            Err(invalid(what, "the attached entry's id cannot be used"))
        }
        _ => Ok(()),
    }
}

/// A brush stroke.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stroke {
    /// The id, from the file's `next_id`.
    pub id: u64,
    /// What the brush does.
    pub tool: BrushTool,
    /// The path of the brush, `(lat, lon)`.
    pub points: Vec<(f64, f64)>,
    /// Brush radius in real metres.
    pub radius_m: f64,
    /// Metres at the centre (raise, lower) or a share 0.01 to 1 (smooth, flatten).
    pub strength: f64,
    /// When the stroke applies.
    #[serde(default)]
    pub stage: Stage,
    /// Who made the stroke.
    #[serde(default)]
    pub by: By,
}

/// A [`Stroke`] that has no id yet.
#[derive(Debug, Clone, PartialEq)]
pub struct NewStroke {
    /// What the brush does.
    pub tool: BrushTool,
    /// The path of the brush, `(lat, lon)`.
    pub points: Vec<(f64, f64)>,
    /// Brush radius in real metres.
    pub radius_m: f64,
    /// Metres at the centre (raise, lower) or a share 0.01 to 1 (smooth, flatten).
    pub strength: f64,
    /// When the stroke applies.
    pub stage: Stage,
    /// Who made the stroke.
    pub by: By,
}

impl Stroke {
    /// The stroke `new` with the id `id`.
    #[must_use]
    pub fn from_new(id: u64, new: NewStroke) -> Stroke {
        Stroke {
            id,
            tool: new.tool,
            points: new.points,
            radius_m: new.radius_m,
            strength: new.strength,
            stage: new.stage,
            by: new.by,
        }
    }
}

fn default_blend() -> f64 {
    10.0
}

/// An earthwork shape.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Shape {
    /// The id, from the file's `next_id`.
    pub id: u64,
    /// The kind.
    pub kind: ShapeKind,
    /// The outline of an area kind, `(lat, lon)`, not closed (the last point is not the first again).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ring: Vec<(f64, f64)>,
    /// The centre line of a line kind, `(lat, lon)`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub line: Vec<(f64, f64)>,
    /// Width of a line kind in real metres.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width_m: Option<f64>,
    /// The height of pad, cut, fill and terrace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<Height>,
    /// The height at the start of a ramp.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<Height>,
    /// The height at the end of a ramp.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<Height>,
    /// Height of a mound or an embankment, depth of a pit or a ditch, in real metres.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height_m: Option<f64>,
    /// Width of the soft edge in real metres.
    #[serde(default = "default_blend")]
    pub blend_m: f64,
    /// When the shape applies.
    #[serde(default)]
    pub stage: Stage,
    /// The element the shape belongs to, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attached: Option<Attached>,
    /// Who made the shape.
    #[serde(default)]
    pub by: By,
}

/// A [`Shape`] that has no id yet.
#[derive(Debug, Clone, PartialEq)]
pub struct NewShape {
    /// The kind.
    pub kind: ShapeKind,
    /// The outline of an area kind.
    pub ring: Vec<(f64, f64)>,
    /// The centre line of a line kind.
    pub line: Vec<(f64, f64)>,
    /// Width of a line kind in real metres.
    pub width_m: Option<f64>,
    /// The height of pad, cut, fill and terrace.
    pub target: Option<Height>,
    /// The height at the start of a ramp.
    pub from: Option<Height>,
    /// The height at the end of a ramp.
    pub to: Option<Height>,
    /// Height of a mound or an embankment, depth of a pit or a ditch.
    pub height_m: Option<f64>,
    /// Width of the soft edge in real metres.
    pub blend_m: f64,
    /// When the shape applies.
    pub stage: Stage,
    /// The element the shape belongs to, if any.
    pub attached: Option<Attached>,
    /// Who made the shape.
    pub by: By,
}

impl Shape {
    /// The shape `new` with the id `id`.
    #[must_use]
    pub fn from_new(id: u64, new: NewShape) -> Shape {
        Shape {
            id,
            kind: new.kind,
            ring: new.ring,
            line: new.line,
            width_m: new.width_m,
            target: new.target,
            from: new.from,
            to: new.to,
            height_m: new.height_m,
            blend_m: new.blend_m,
            stage: new.stage,
            attached: new.attached,
            by: new.by,
        }
    }
}

/// The content of `edits/terrain.toml`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct TerrainEdits {
    /// File format version; 1.
    pub format: u32,
    /// The id the next stroke or shape gets; greater than every id in the file.
    pub next_id: u64,
    /// Brush strokes (`[[stroke]]`).
    #[serde(rename = "stroke")]
    pub strokes: Vec<Stroke>,
    /// Earthwork shapes (`[[shape]]`).
    #[serde(rename = "shape")]
    pub shapes: Vec<Shape>,
}

impl Default for TerrainEdits {
    fn default() -> Self {
        TerrainEdits {
            format: 1,
            next_id: 1,
            strokes: Vec::new(),
            shapes: Vec::new(),
        }
    }
}

pub(super) fn check_range(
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

fn check_height(what: &str, height: Option<Height>) -> Result<(), EditsError> {
    match height {
        Some(Height::Offset(v)) => {
            check_range(what, v, &OFFSET_M, "an offset is outside -500..500 m")
        }
        Some(Height::Level(v)) => check_range(what, v, &LEVEL_M, "a level is outside -500..9000 m"),
        None => Ok(()),
    }
}

pub(super) fn check_points(
    what: &str,
    points: &[(f64, f64)],
    min: usize,
    max: usize,
    distinct: bool,
) -> Result<(), EditsError> {
    // The length is checked before any per-point work.
    if points.len() > max {
        return Err(invalid(what, "too many points"));
    }
    if points.len() < min {
        return Err(invalid(what, "too few points"));
    }
    for &(lat, lon) in points {
        check_position(what, lat, lon)?;
    }
    if distinct {
        let mut sorted: Vec<(f64, f64)> = points.to_vec();
        sorted.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
        if sorted.windows(2).any(
            |w| matches!(w, [a, b] if a.0.total_cmp(&b.0).is_eq() && a.1.total_cmp(&b.1).is_eq()),
        ) {
            return Err(invalid(what, "a point is repeated"));
        }
    }
    Ok(())
}

fn check_stroke_fields(what: &str, new: &NewStroke) -> Result<(), EditsError> {
    check_points(what, &new.points, 1, MAX_STROKE_POINTS, false)?;
    check_range(
        what,
        new.radius_m,
        &RADIUS_M,
        "radius is outside 0.5..500 m",
    )?;
    match new.tool {
        BrushTool::Raise | BrushTool::Lower => check_range(
            what,
            new.strength,
            &STRENGTH_RAISE_M,
            "strength is outside 0.01..50 m",
        ),
        BrushTool::Smooth | BrushTool::Flatten => check_range(
            what,
            new.strength,
            &STRENGTH_FRACTION,
            "strength is outside 0.01..1",
        ),
    }
}

fn check_shape_fields(what: &str, s: &NewShape) -> Result<(), EditsError> {
    check_range(what, s.blend_m, &BLEND_M, "blend is outside 0..200 m")?;
    check_height(what, s.target)?;
    check_height(what, s.from)?;
    check_height(what, s.to)?;
    if s.kind.is_area() {
        if !s.line.is_empty() || s.width_m.is_some() {
            return Err(invalid(what, "an area has a ring, no line and no width"));
        }
        check_points(what, &s.ring, 3, MAX_SHAPE_POINTS, true)?;
    } else {
        if !s.ring.is_empty() {
            return Err(invalid(what, "a line shape has a line, no ring"));
        }
        check_points(what, &s.line, 2, MAX_SHAPE_POINTS, false)?;
        let Some(width) = s.width_m else {
            return Err(invalid(what, "a line shape needs width_m"));
        };
        check_range(what, width, &WIDTH_M, "width is outside 0.5..200 m")?;
    }
    let needs_target = matches!(
        s.kind,
        ShapeKind::Pad | ShapeKind::Cut | ShapeKind::Fill | ShapeKind::Terrace
    );
    if needs_target != s.target.is_some() {
        return Err(invalid(
            what,
            if needs_target {
                "this kind needs a target"
            } else {
                "this kind has no target"
            },
        ));
    }
    let ramp = s.kind == ShapeKind::Ramp;
    if ramp != (s.from.is_some() && s.to.is_some())
        || (!ramp && (s.from.is_some() || s.to.is_some()))
    {
        return Err(invalid(
            what,
            "only a ramp has from and to, and it needs both",
        ));
    }
    let needs_height = matches!(
        s.kind,
        ShapeKind::Mound | ShapeKind::Pit | ShapeKind::Ditch | ShapeKind::Embankment
    );
    if needs_height != s.height_m.is_some() {
        return Err(invalid(
            what,
            if needs_height {
                "this kind needs height_m"
            } else {
                "this kind has no height_m"
            },
        ));
    }
    if let Some(h) = s.height_m {
        check_range(what, h, &HEIGHT_M, "height_m is outside 0..100 m")?;
    }
    Ok(())
}

impl TerrainEdits {
    /// Reads the file's text and checks it.
    ///
    /// # Errors
    /// [`EditsError::Parse`] for damaged TOML, [`EditsError::Invalid`] for content that cannot be used.
    pub fn parse(text: &str) -> Result<TerrainEdits, EditsError> {
        let edits: TerrainEdits = toml::from_str(text)?;
        edits.validate()?;
        Ok(edits)
    }

    /// Checks everything [`TerrainEdits::parse`] checks.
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
        if self.shapes.len() > MAX_SHAPES {
            return Err(invalid("file", "too many shapes"));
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
                &NewStroke {
                    tool: stroke.tool,
                    points: stroke.points.clone(),
                    radius_m: stroke.radius_m,
                    strength: stroke.strength,
                    stage: stroke.stage,
                    by: stroke.by,
                },
            )?;
        }
        for shape in &self.shapes {
            let what = format!("shape {}", shape.id);
            if shape.id == 0 || shape.id >= self.next_id {
                return Err(invalid(&what, "id is not below next_id"));
            }
            if !ids.insert(shape.id) {
                return Err(invalid(&what, "id is used twice"));
            }
            check_attached(&what, shape.attached)?;
            check_shape_fields(
                &what,
                &NewShape {
                    kind: shape.kind,
                    ring: shape.ring.clone(),
                    line: shape.line.clone(),
                    width_m: shape.width_m,
                    target: shape.target,
                    from: shape.from,
                    to: shape.to,
                    height_m: shape.height_m,
                    blend_m: shape.blend_m,
                    stage: shape.stage,
                    attached: shape.attached,
                    by: shape.by,
                },
            )?;
        }
        Ok(())
    }

    fn path(project_dir: &Path) -> PathBuf {
        project_dir.join(EDITS_DIR).join(TERRAIN_FILE)
    }

    /// Reads `edits/terrain.toml` below `project_dir`; a missing file is the empty edit set.
    ///
    /// # Errors
    /// [`EditsError`] if the file exists but cannot be read, is damaged, or cannot be used.
    pub fn load(project_dir: &Path) -> Result<TerrainEdits, EditsError> {
        let path = Self::path(project_dir);
        match std::fs::read_to_string(&path) {
            Ok(text) => Self::parse(&text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(TerrainEdits::default()),
            Err(source) => Err(EditsError::Io { path, source }),
        }
    }

    /// Checks and writes `edits/terrain.toml` below `project_dir`, atomically.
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

    /// Adds a brush stroke and returns its id.
    ///
    /// # Errors
    /// [`EditsError::Invalid`] if the stroke cannot be used or there are too many strokes; the set is unchanged.
    pub fn add_stroke(&mut self, new: NewStroke) -> Result<u64, EditsError> {
        let what = "new stroke";
        check_stroke_fields(what, &new)?;
        if self.strokes.len() >= MAX_STROKES {
            return Err(invalid(what, "too many strokes"));
        }
        let id = self.take_id(what)?;
        self.strokes.push(Stroke::from_new(id, new));
        Ok(id)
    }

    /// Adds an earthwork shape and returns its id.
    ///
    /// # Errors
    /// [`EditsError::Invalid`] if the shape cannot be used or there are too many shapes; the set is unchanged.
    pub fn add_shape(&mut self, new: NewShape) -> Result<u64, EditsError> {
        let what = "new shape";
        check_shape_fields(what, &new)?;
        check_attached(what, new.attached)?;
        if self.shapes.len() >= MAX_SHAPES {
            return Err(invalid(what, "too many shapes"));
        }
        let id = self.take_id(what)?;
        self.shapes.push(Shape::from_new(id, new));
        Ok(id)
    }

    /// Replaces the shape `id` by `new`; the id and the place in the order stay.
    ///
    /// # Errors
    /// [`EditsError::Invalid`] if there is no such shape or the new one cannot be used; the set is unchanged.
    pub fn replace_shape(&mut self, id: u64, new: NewShape) -> Result<(), EditsError> {
        let what = format!("shape {id}");
        check_shape_fields(&what, &new)?;
        check_attached(&what, new.attached)?;
        let slot = self
            .shapes
            .iter_mut()
            .find(|s| s.id == id)
            .ok_or_else(|| invalid(&what, "unknown shape"))?;
        *slot = Shape::from_new(id, new);
        Ok(())
    }

    /// Deletes the stroke or shape with this id.
    ///
    /// # Errors
    /// [`EditsError::Invalid`] if there is none.
    pub fn delete(&mut self, id: u64) -> Result<(), EditsError> {
        if let Some(index) = self.strokes.iter().position(|s| s.id == id) {
            self.strokes.remove(index);
            return Ok(());
        }
        if let Some(index) = self.shapes.iter().position(|s| s.id == id) {
            self.shapes.remove(index);
            return Ok(());
        }
        Err(invalid(&format!("element {id}"), "unknown stroke or shape"))
    }

    /// Deletes every shape attached to `attached` and returns how many there were.
    pub fn delete_attached_to(&mut self, attached: &Attached) -> usize {
        let before = self.shapes.len();
        self.shapes
            .retain(|s| s.attached.as_ref() != Some(attached));
        before - self.shapes.len()
    }

    /// Deletes every shape attached to `way` and returns how many there were.
    pub fn delete_attached(&mut self, way: ElementId) -> usize {
        self.delete_attached_to(&Attached::Way(way))
    }
}
