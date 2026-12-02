// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The object tools: the JSON of a placed model, an edit of a generated object and a bridge replacement, the list of
//! the game's models and the arguments of the tools. Positions are `[x, y]` map metres from the south-west corner, as
//! the road tools take them; rotations are degrees clockwise from north and scales are multipliers, as the editor
//! shows them.

use naves_core::catalog::{Family, PieceCatalog};
use naves_core::edits::{BridgeReplacement, HeightMode, ObjectAction, ObjectEdit, PlacedModel};
use naves_export::generate::{BuiltSpan, Source};
use rmcp::schemars;
use serde::Deserialize;
use serde_json::{Value, json};

/// Arguments of `object_delete`.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct IdParams {
    /// The placed model, object edit or bridge replacement, as `objects_list` names it.
    pub id: u64,
}

/// Arguments of `model_place`.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct PlaceParams {
    /// The model, as `catalog_search` gives its path.
    pub model: String,
    /// Where it stands, `[x, y]` in map metres.
    pub point: [f64; 2],
    /// The rotation in degrees clockwise from north (default 0).
    pub yaw_deg: Option<f64>,
    /// The uniform scale (0.1 to 10, default 1).
    pub scale: Option<f64>,
    /// How high it stands above the ground, in real metres (default: on the ground).
    pub height: Option<f64>,
}

/// Arguments of `model_change`.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ChangeParams {
    /// The placed model, as `objects_list` names it.
    pub id: u64,
    /// The new model; the model keeps its model when left out.
    pub model: Option<String>,
    /// The new position, `[x, y]` in map metres.
    pub point: Option<[f64; 2]>,
    /// The new rotation in degrees clockwise from north.
    pub yaw_deg: Option<f64>,
    /// The new uniform scale (0.1 to 10).
    pub scale: Option<f64>,
    /// The new height above the ground, in real metres; 0 puts it on the ground.
    pub height: Option<f64>,
}

/// Arguments of `object_edit`.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct EditParams {
    /// The object of the last build, as `<preset>/<feature>/<slot>` (`road/123:1-5/4`).
    pub object: String,
    /// What to do: `moved`, `deleted` or `replaced`.
    pub action: String,
    /// Where a moved object stands, `[x, y]` in map metres.
    pub point: Option<[f64; 2]>,
    /// The rotation of a moved object in degrees clockwise from north (default: as it was generated).
    pub yaw_deg: Option<f64>,
    /// The model of a replaced object, as `catalog_search` gives its path.
    pub model: Option<String>,
}

/// Arguments of `bridge_replace`.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct BridgeParams {
    /// The span of the last build, as `objects_list` names it (`"123:1-5"`).
    pub span: String,
    /// The bridge model, as `catalog_search` gives its path.
    pub model: String,
    /// The uniform scale (0.5 to 2.0); left out to scale a bridge model to the span.
    pub scale: Option<f64>,
    /// How far above the deck it stands, in real metres (default 0).
    pub offset_m: Option<f64>,
}

/// How many models `catalog_search` returns at most, whatever it is asked for.
pub const SEARCH_LIMIT: usize = 50;

/// Arguments of `catalog_search`.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct SearchParams {
    /// Words: a model matches when its path or its group holds every word, whatever the case.
    pub query: String,
    /// At most this many models (default and maximum 50).
    pub limit: Option<u32>,
}

/// Rounds to 0.01 m.
fn centimetres(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

/// A position in map metres, rounded to 0.01 m; `None` for one that cannot be projected.
fn point_json(source: &Source, at: (f64, f64)) -> Option<Value> {
    let (x, y) = source.frame.to_map(at.0, at.1).ok()?;
    (x.is_finite() && y.is_finite()).then(|| json!([centimetres(x), centimetres(y)]))
}

/// The height a placed model stands at: `"ground"` or `{"offset": metres}`.
fn height_json(height: HeightMode) -> Value {
    json!(height)
}

/// What was done to a generated object, in map metres.
fn action_json(source: &Source, action: &ObjectAction) -> Value {
    match action {
        ObjectAction::Moved { at, yaw_deg } => json!({
            "kind": "moved",
            "point": point_json(source, *at),
            "yaw_deg": yaw_deg,
        }),
        ObjectAction::Deleted => json!({"kind": "deleted"}),
        ObjectAction::Replaced { model } => json!({"kind": "replaced", "model": model}),
    }
}

/// The JSON of a placed model as the tools show it: `{id, model, point, yaw_deg, scale, height, earthwork, by}`.
#[must_use]
pub fn model_json(source: &Source, model: &PlacedModel) -> Value {
    json!({
        "id": model.id,
        "model": model.model,
        "point": point_json(source, model.at),
        "yaw_deg": centimetres(model.yaw_deg),
        "scale": model.scale,
        "height": height_json(model.height),
        "earthwork": model.earthwork,
        "by": model.by,
    })
}

/// The JSON of an edit of a generated object as the tools show it: `{id, object, model, at, action, by}`, where
/// `model` and `at` are what the object was when the edit was made.
#[must_use]
pub fn object_edit_json(source: &Source, edit: &ObjectEdit) -> Value {
    json!({
        "id": edit.id,
        "object": edit.object.to_string(),
        "model": edit.generated_model,
        "at": point_json(source, edit.generated_at),
        "action": action_json(source, &edit.edit),
        "by": edit.by,
    })
}

/// The JSON of a bridge replacement as the tools show it: `{id, at, ways, model, scale, yaw_deg, offset_m,
/// earthwork, by}`.
#[must_use]
pub fn bridge_json(source: &Source, bridge: &BridgeReplacement) -> Value {
    json!({
        "id": bridge.id,
        "at": point_json(source, bridge.at),
        "ways": bridge.ways.iter().map(ToString::to_string).collect::<Vec<_>>(),
        "model": bridge.model,
        "scale": bridge.scale,
        "yaw_deg": bridge.yaw_deg.map(centimetres),
        "offset_m": bridge.offset_m,
        "earthwork": bridge.earthwork,
        "by": bridge.by,
    })
}

/// The JSON of a built span as the tools show it: `{id, at, ways, length, width, kind}`. A span is what a bridge
/// replacement takes as a whole; `at` is the middle of the deck and `ways` the OpenStreetMap ways it was made from.
#[must_use]
pub fn span_json(span: &BuiltSpan) -> Value {
    json!({
        "id": span.id,
        "at": [centimetres(span.at.0), centimetres(span.at.1)],
        "ways": span
            .ways
            .iter()
            .filter_map(|&raw| naves_core::edits::ElementId::from_raw(raw))
            .map(|id| id.to_string())
            .collect::<Vec<_>>(),
        "length": centimetres(span.length),
        "width": centimetres(span.width),
        "kind": span.kind,
    })
}

/// The JSON of one model of the game's files, as `catalog_search` shows it: `{path, group, length_m, width_m,
/// footprint}`. The size and the footprint are `null` for a model whose size the catalogue could not read.
#[must_use]
pub fn catalog_json(catalog: &PieceCatalog, path: &str, group: &str) -> Value {
    let footprint = catalog.footprint(path);
    let (length, width) = match footprint.as_deref() {
        Some(outline) => {
            let (mut west, mut east) = (f64::INFINITY, f64::NEG_INFINITY);
            let (mut south, mut north) = (f64::INFINITY, f64::NEG_INFINITY);
            for &(x, y) in outline {
                west = west.min(x);
                east = east.max(x);
                south = south.min(y);
                north = north.max(y);
            }
            (
                Some(centimetres(east - west)),
                Some(centimetres(north - south)),
            )
        }
        None => (None, None),
    };
    json!({
        "path": path,
        "group": group,
        "length_m": length,
        "width_m": width,
        "footprint": footprint.map(|outline| {
            outline
                .iter()
                .map(|&(x, y)| json!([centimetres(x), centimetres(y)]))
                .collect::<Vec<_>>()
        }),
    })
}

/// Every model of the game's files with the group the editor lists it in: the pieces of every family, the junctions,
/// the bridges and the panels, in that order.
#[must_use]
pub fn catalog_entries(catalog: &PieceCatalog) -> Vec<(String, String)> {
    let mut entries = Vec::new();
    for family in Family::ALL {
        let group = format!(
            "Pieces, {}",
            crate::gui::levels::roads::family_name(family).to_lowercase()
        );
        for piece in catalog.pieces(family) {
            entries.push((piece.model.clone(), group.clone()));
        }
    }
    for junction in catalog.junctions() {
        entries.push((junction.model.clone(), "Junctions".to_string()));
    }
    for bridge in catalog.bridges() {
        entries.push((bridge.model.clone(), "Bridges".to_string()));
    }
    for panel in catalog.panels() {
        entries.push((panel.model.clone(), "Panels".to_string()));
    }
    entries
}

/// The models whose path or group holds every whitespace-separated word of `query`, whatever the case, sorted by
/// path: the first `limit` of them, and whether there are more.
#[must_use]
pub fn search(catalog: &PieceCatalog, query: &str, limit: usize) -> (Vec<Value>, bool) {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    let mut matching: Vec<(String, String)> = catalog_entries(catalog)
        .into_iter()
        .filter(|(path, group)| {
            let (path, group) = (path.to_lowercase(), group.to_lowercase());
            words
                .iter()
                .all(|word| path.contains(word.as_str()) || group.contains(word.as_str()))
        })
        .collect();
    matching.sort_by(|a, b| a.0.cmp(&b.0));
    let more = matching.len() > limit;
    let models = matching
        .iter()
        .take(limit)
        .map(|(path, group)| catalog_json(catalog, path, group))
        .collect();
    (models, more)
}

/// The height a placed model stands at, from the metres a tool got: on the ground, or that far above it.
#[must_use]
pub fn height_of(metres: Option<f64>) -> HeightMode {
    metres.map_or(HeightMode::Ground, HeightMode::Offset)
}
