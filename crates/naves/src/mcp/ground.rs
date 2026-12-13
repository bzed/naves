// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The ground tools: the JSON of a painted stroke and area and the arguments of the tools. Positions are `[x, y]`
//! map metres from the south-west corner, as the terrain tools take them; `radius_m` is real metres and `edge_m`
//! map metres, as `edits/ground.toml` has them.

use naves_core::edits::{ClassSet, EdgeSet, GroundArea, GroundStroke, NewGroundArea};
use naves_core::surface::SurfaceClass;
use naves_export::generate::Source;
use rmcp::schemars;
use serde::Deserialize;
use serde_json::{Value, json};

use super::terrain;

/// The word that puts a class or an edge back to what the map decided, as `edits/ground.toml` has it.
const AUTO: &str = "auto";

/// The width of the soft edge as the tools take it: a number of map metres, or `"auto"`.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, schemars::JsonSchema)]
#[serde(untagged)]
pub enum EdgeArg {
    /// A width in map metres, 0 to 32.
    Metres(f64),
    /// Put back the width the project gives the cell (`[ground] edge_m`).
    Auto(AutoWord),
}

/// The word `"auto"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum AutoWord {
    /// Put back what the map decided.
    Auto,
}

impl From<EdgeArg> for EdgeSet {
    fn from(arg: EdgeArg) -> Self {
        match arg {
            EdgeArg::Metres(metres) => EdgeSet::Metres(metres),
            EdgeArg::Auto(_) => EdgeSet::Auto,
        }
    }
}

/// Arguments of `ground_stroke_add`.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct StrokeAddParams {
    /// The path of the brush, one point or more, as `[x, y]` in map metres.
    pub points: Vec<[f64; 2]>,
    /// The radius of the brush, in real metres (0.5 to 500).
    pub radius_m: f64,
    /// The ground class to paint, `"auto"` to put back the class the map decided, or nothing to keep it.
    pub class: Option<String>,
    /// The width of the soft edge in map metres (0 to 32), `"auto"` for the project's width, or nothing to keep it.
    pub edge_m: Option<EdgeArg>,
}

/// Arguments of `ground_area_add`.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct AreaAddParams {
    /// The outline (three points or more, not closed), as `[x, y]` in map metres.
    pub points: Vec<[f64; 2]>,
    /// The ground class to paint, `"auto"` to put back the class the map decided, or nothing to keep it.
    pub class: Option<String>,
    /// The width of the soft edge in map metres (0 to 32), `"auto"` for the project's width, or nothing to keep it.
    pub edge_m: Option<EdgeArg>,
}

/// Arguments of `ground_area_change`.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct AreaChangeParams {
    /// The area, as `ground_list` names it.
    pub id: u64,
    /// The new outline, as `[x, y]` in map metres; the area keeps its ring when left out.
    pub points: Option<Vec<[f64; 2]>>,
    /// The new class, or `"auto"` for the one the map decided.
    pub class: Option<String>,
    /// The new width of the soft edge in map metres, or `"auto"` for the project's width.
    pub edge_m: Option<EdgeArg>,
}

/// Arguments of `ground_delete`.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct IdParams {
    /// The stroke or area, as `ground_list` names it.
    pub id: u64,
}

/// The class a tool got.
///
/// # Errors
/// The text is neither a class id nor `"auto"`; the message lists the ids.
pub fn parse_class(text: &str) -> Result<ClassSet, String> {
    if text.eq_ignore_ascii_case(AUTO) {
        return Ok(ClassSet::Auto);
    }
    SurfaceClass::from_id(&text.to_ascii_lowercase())
        .map(ClassSet::Class)
        .ok_or_else(|| {
            let ids: Vec<&str> = SurfaceClass::ALL.iter().map(|class| class.id()).collect();
            format!(
                "not a ground class: {text:?}; the classes are {} or \"auto\"",
                ids.join(", ")
            )
        })
}

/// The class a tool got, or nothing when it left the class out.
///
/// # Errors
/// As [`parse_class`].
pub fn class_of(class: Option<&str>) -> Result<Option<ClassSet>, String> {
    class.map(parse_class).transpose()
}

/// The width of the soft edge a tool got, or nothing when it left the width out.
#[must_use]
pub fn edge_of(edge_m: Option<EdgeArg>) -> Option<EdgeSet> {
    edge_m.map(EdgeSet::from)
}

/// The JSON of a painted stroke as the tools show it: `{id, points, radius_m, class, edge_m, by}`.
#[must_use]
pub fn stroke_json(source: &Source, stroke: &GroundStroke) -> Value {
    json!({
        "id": stroke.id,
        "points": terrain::map_points(source, &stroke.points),
        "radius_m": stroke.radius_m,
        "class": stroke.class,
        "edge_m": stroke.edge_m,
        "by": stroke.by,
    })
}

/// The JSON of a painted area as the tools show it: `{id, points, class, edge_m, by}`.
#[must_use]
pub fn area_json(source: &Source, area: &GroundArea) -> Value {
    json!({
        "id": area.id,
        "points": terrain::map_points(source, &area.ring),
        "class": area.class,
        "edge_m": area.edge_m,
        "by": area.by,
    })
}

/// The map points of a stroke, in metres; a point that cannot be projected is left out.
#[must_use]
pub fn stroke_points(source: &Source, stroke: &GroundStroke) -> Vec<(f64, f64)> {
    terrain::metres(source, &stroke.points)
}

/// The map points of the outline of an area, in metres; a point that cannot be projected is left out.
#[must_use]
pub fn area_points(source: &Source, area: &GroundArea) -> Vec<(f64, f64)> {
    terrain::metres(source, &area.ring)
}

/// The area `area` as an edit that keeps every field: what a change that leaves a field out keeps.
#[must_use]
pub fn new_area_of(area: &GroundArea) -> NewGroundArea {
    NewGroundArea {
        ring: area.ring.clone(),
        class: area.class,
        edge_m: area.edge_m,
        by: area.by,
    }
}
