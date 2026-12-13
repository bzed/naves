// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The terrain tools: the JSON of a brush stroke and an earthwork shape, the conversion of the map points the tools
//! take and the arguments of the tools. Positions are `[x, y]` map metres from the south-west corner, as the road
//! tools take them; sizes and heights are real metres.

use naves_core::edits::{Attached, BrushTool, Height, NewShape, Shape, ShapeKind, Stage, Stroke};
use naves_export::generate::Source;
use rmcp::schemars;
use serde::Deserialize;
use serde_json::{Value, json};

/// The width of the soft edge a shape gets when a tool does not give one, as `edits/terrain.toml` has it.
pub const DEFAULT_BLEND_M: f64 = 10.0;

/// Arguments of `terrain_delete`.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct IdParams {
    /// The stroke or shape, as `terrain_list` names it.
    pub id: u64,
}

/// A height as the tools take it: `{"offset": 2.5}`, metres relative to the ground as it is there, or
/// `{"level": 480.0}`, metres above the datum of the elevation data.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HeightArg {
    /// Relative to the ground.
    Offset(f64),
    /// Absolute, above the datum.
    Level(f64),
}

impl From<HeightArg> for Height {
    fn from(arg: HeightArg) -> Self {
        match arg {
            HeightArg::Offset(metres) => Height::Offset(metres),
            HeightArg::Level(metres) => Height::Level(metres),
        }
    }
}

/// Arguments of `terrain_shape_add`.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ShapeAddParams {
    /// The kind: pad, cut, fill, mound or pit (an area) or ramp, ditch, embankment or terrace (a line).
    pub kind: String,
    /// The outline of an area (three points or more, not closed) or the centre line of a line shape (two or more),
    /// as `[x, y]` in map metres.
    pub points: Vec<[f64; 2]>,
    /// The width of a line shape, in real metres.
    pub width_m: Option<f64>,
    /// The height of a pad, cut, fill or terrace.
    pub target: Option<HeightArg>,
    /// The height at the start of a ramp.
    pub from: Option<HeightArg>,
    /// The height at the end of a ramp.
    pub to: Option<HeightArg>,
    /// The height of a mound or an embankment, the depth of a pit or a ditch, in real metres.
    pub height_m: Option<f64>,
    /// The width of the soft edge, in real metres (default 10).
    pub blend_m: Option<f64>,
    /// `ground` (default: before the roads) or `finish` (after them).
    pub stage: Option<String>,
}

/// Arguments of `terrain_shape_change`.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ShapeChangeParams {
    /// The shape, as `terrain_list` names it.
    pub id: u64,
    /// The new kind; the shape keeps its kind when left out.
    pub kind: Option<String>,
    /// The new outline or centre line, as `[x, y]` in map metres; the shape keeps its points when left out.
    pub points: Option<Vec<[f64; 2]>>,
    /// The new width of a line shape, in real metres.
    pub width_m: Option<f64>,
    /// The new height of a pad, cut, fill or terrace.
    pub target: Option<HeightArg>,
    /// The new height at the start of a ramp.
    pub from: Option<HeightArg>,
    /// The new height at the end of a ramp.
    pub to: Option<HeightArg>,
    /// The new height of a mound or an embankment, the new depth of a pit or a ditch.
    pub height_m: Option<f64>,
    /// The new width of the soft edge, in real metres.
    pub blend_m: Option<f64>,
    /// `ground` or `finish`.
    pub stage: Option<String>,
}

/// Arguments of `terrain_stroke_add`.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct StrokeParams {
    /// What the brush does: raise, lower, smooth or flatten.
    pub tool: String,
    /// The path of the brush, one point or more, as `[x, y]` in map metres.
    pub points: Vec<[f64; 2]>,
    /// The radius of the brush, in real metres (0.5 to 500).
    pub radius_m: f64,
    /// Metres at the centre of a raise or a lower stroke; the share (0.01 to 1) of a smooth or flatten stroke.
    pub strength: f64,
    /// `ground` (default: before the roads) or `finish` (after them).
    pub stage: Option<String>,
}

/// The kind of a shape, from the name a tool got.
///
/// # Errors
/// The text is not a kind; the message lists the kinds.
pub fn parse_kind(text: &str) -> Result<ShapeKind, String> {
    Ok(match text.to_ascii_lowercase().as_str() {
        "pad" => ShapeKind::Pad,
        "cut" => ShapeKind::Cut,
        "fill" => ShapeKind::Fill,
        "mound" => ShapeKind::Mound,
        "pit" => ShapeKind::Pit,
        "ramp" => ShapeKind::Ramp,
        "ditch" => ShapeKind::Ditch,
        "embankment" => ShapeKind::Embankment,
        "terrace" => ShapeKind::Terrace,
        other => {
            return Err(format!(
                "not a kind of shape: {other:?}; the kinds are pad, cut, fill, mound and pit (an area) and ramp, \
ditch, embankment and terrace (a line)"
            ));
        }
    })
}

/// What a brush stroke does, from the name a tool got.
///
/// # Errors
/// The text is not a tool; the message lists them.
pub fn parse_tool(text: &str) -> Result<BrushTool, String> {
    Ok(match text.to_ascii_lowercase().as_str() {
        "raise" => BrushTool::Raise,
        "lower" => BrushTool::Lower,
        "smooth" => BrushTool::Smooth,
        "flatten" => BrushTool::Flatten,
        other => {
            return Err(format!(
                "not a brush: {other:?}; the brushes are raise, lower, smooth and flatten"
            ));
        }
    })
}

/// When an edit applies, from the name a tool got.
///
/// # Errors
/// The text is not a stage; the message lists them.
pub fn parse_stage(text: &str) -> Result<Stage, String> {
    Ok(match text.to_ascii_lowercase().as_str() {
        "ground" => Stage::Ground,
        "finish" => Stage::Finish,
        other => {
            return Err(format!(
                "not a stage: {other:?}; the stages are ground (before the roads) and finish (after them)"
            ));
        }
    })
}

/// The stage a tool got, or the default of the edit file.
///
/// # Errors
/// As [`parse_stage`].
pub fn stage_of(stage: Option<&str>) -> Result<Stage, String> {
    stage.map_or(Ok(Stage::Ground), parse_stage)
}

/// Rounds to 0.01 m.
fn centimetres(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

/// Map points in the tools' notation: `[x, y]`, rounded to 0.01 m. A point that cannot be projected is left out.
#[must_use]
pub fn map_points(source: &Source, points: &[(f64, f64)]) -> Vec<Value> {
    metres(source, points)
        .into_iter()
        .map(|(x, y)| json!([centimetres(x), centimetres(y)]))
        .collect()
}

/// The map points of `points` (degrees), in metres; a point that cannot be projected is left out.
#[must_use]
pub fn metres(source: &Source, points: &[(f64, f64)]) -> Vec<(f64, f64)> {
    points
        .iter()
        .filter_map(|&(lat, lon)| {
            let (x, y) = source.frame.to_map(lat, lon).ok()?;
            (x.is_finite() && y.is_finite()).then_some((x, y))
        })
        .collect()
}

/// The map points of a shape: the outline of an area, the centre line of a line shape, in metres. A point that
/// cannot be projected is left out.
#[must_use]
pub fn shape_points(source: &Source, shape: &Shape) -> Vec<(f64, f64)> {
    if shape.kind.is_area() {
        metres(source, &shape.ring)
    } else {
        metres(source, &shape.line)
    }
}

/// The map points of a brush stroke, in metres; a point that cannot be projected is left out.
#[must_use]
pub fn stroke_points(source: &Source, stroke: &Stroke) -> Vec<(f64, f64)> {
    metres(source, &stroke.points)
}

/// The element a shape belongs to: `null`, or `{kind, id}` with the id as the tool that lists it names it.
fn attached_json(attached: Option<Attached>) -> Value {
    match attached {
        None => Value::Null,
        Some(Attached::Way(id)) => json!({"kind": "way", "id": id.to_string()}),
        Some(Attached::Model(id)) => json!({"kind": "model", "id": id}),
        Some(Attached::Bridge(id)) => json!({"kind": "bridge", "id": id}),
    }
}

/// The JSON of a shape as the tools show it: `{id, kind, points, width_m, target, from, to, height_m, blend_m,
/// stage, attached, by}`. `points` is the outline of an area and the centre line of a line shape.
#[must_use]
pub fn shape_json(source: &Source, shape: &Shape) -> Value {
    let points = if shape.kind.is_area() {
        &shape.ring
    } else {
        &shape.line
    };
    json!({
        "id": shape.id,
        "kind": shape.kind,
        "points": map_points(source, points),
        "width_m": shape.width_m,
        "target": shape.target,
        "from": shape.from,
        "to": shape.to,
        "height_m": shape.height_m,
        "blend_m": shape.blend_m,
        "stage": shape.stage,
        "attached": attached_json(shape.attached),
        "by": shape.by,
    })
}

/// The JSON of a brush stroke as the tools show it: `{id, tool, points, radius_m, strength, stage, by}`.
#[must_use]
pub fn stroke_json(source: &Source, stroke: &Stroke) -> Value {
    json!({
        "id": stroke.id,
        "tool": stroke.tool,
        "points": map_points(source, &stroke.points),
        "radius_m": stroke.radius_m,
        "strength": stroke.strength,
        "stage": stroke.stage,
        "by": stroke.by,
    })
}

/// The shape `shape` as an edit that keeps every field: what a change that leaves a field out keeps.
#[must_use]
pub fn new_shape_of(shape: &Shape, kind: ShapeKind) -> NewShape {
    NewShape {
        kind,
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
    }
}

/// Sets the points of `shape` to `geo` (the map points of the tool, converted), as the ring of an area or the line
/// of a line shape.
pub fn set_points(shape: &mut NewShape, geo: Vec<(f64, f64)>) {
    if shape.kind.is_area() {
        shape.ring = geo;
        shape.line = Vec::new();
    } else {
        shape.line = geo;
        shape.ring = Vec::new();
    }
}
