// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The object tools: the JSON of a placed model, an edit of a generated object and a bridge replacement, the list of
//! the game's models and the arguments of the tools. Positions are `[x, y]` map metres from the south-west corner, as
//! the road tools take them; rotations are degrees clockwise from north and scales are multipliers, as the editor
//! shows them.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use naves_core::catalog::PieceCatalog;
use naves_core::edits::{
    BridgeReplacement, HeightMode, ObjectAction, ObjectEdit, PlacedModel, Wanted,
};
use naves_export::build::has_own_origin;
use naves_export::generate::{BuiltSpan, Source};
use rmcp::schemars;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::gui::models::{
    MODEL_ID, Read, agent_road_items, box_outline, by_group, category_name, merge_groups,
};
use crate::gui::palette::{PaletteItem, filter};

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
    /// The pitch in degrees, nose up, -180 to 180 (default 0); only 0 for a road part, junction, bridge or panel.
    pub pitch_deg: Option<f64>,
    /// The roll in degrees, right side down, -180 to 180 (default 0); only 0 for a road part, junction, bridge or panel.
    pub roll_deg: Option<f64>,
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
    /// The new pitch in degrees, nose up, -180 to 180; only 0 for a road part, junction, bridge or panel.
    pub pitch_deg: Option<f64>,
    /// The new roll in degrees, right side down, -180 to 180; only 0 for a road part, junction, bridge or panel.
    pub roll_deg: Option<f64>,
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
    /// What to do: `moved`, `deleted`, `replaced`, or `wanted` for a building of OpenStreetMap that the plan dropped.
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
    /// How far above the deck it stands, in real metres (default 0).
    pub offset_m: Option<f64>,
}

/// How many models `catalog_search` returns at most, whatever it is asked for.
pub const SEARCH_LIMIT: usize = 50;

/// Arguments of `catalog_search`.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct SearchParams {
    /// Words: a model matches when each is in its class or file name, in-game name, folders, group or
    /// description, whatever the case.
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

/// The JSON of a placed model as the tools show it: `{id, model, point, yaw_deg, pitch_deg, roll_deg, scale, height,
/// earthwork, by}`.
#[must_use]
pub fn model_json(source: &Source, model: &PlacedModel) -> Value {
    json!({
        "id": model.id,
        "model": model.model,
        "point": point_json(source, model.at),
        "yaw_deg": centimetres(model.yaw_deg),
        "pitch_deg": centimetres(model.pitch_deg),
        "roll_deg": centimetres(model.roll_deg),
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

/// The JSON of a wish for a building as the tools show it: `{id, object, action, by}`, where `action` is
/// `{"kind": "wanted"}`. A wish has no model and no place: the plan decides both again.
#[must_use]
pub fn wanted_json(wanted: &Wanted) -> Value {
    json!({
        "id": wanted.id,
        "object": wanted.object.to_string(),
        "action": {"kind": "wanted"},
        "by": wanted.by,
    })
}

/// The JSON of a bridge replacement as the tools show it: `{id, at, ways, model, yaw_deg, offset_m, earthwork, by}`.
/// There is no scale: the model stands at its own size.
#[must_use]
pub fn bridge_json(source: &Source, bridge: &BridgeReplacement) -> Value {
    json!({
        "id": bridge.id,
        "at": point_json(source, bridge.at),
        "ways": bridge.ways.iter().map(ToString::to_string).collect::<Vec<_>>(),
        "model": bridge.model,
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
    let footprint = catalog.placed_footprint(path);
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
    for (_, group, pieces) in crate::gui::levels::roads::piece_groups(catalog) {
        for piece in pieces {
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

/// The most classes of a model a search result names, and the longest texts it carries.
const RESULT_CLASSES: usize = 16;
const NAME_CHARS: usize = 200;
const DESCRIPTION_CHARS: usize = 300;

/// A text of a game or mod file for an agent: control characters as spaces, at most `max` characters.
fn plain(text: &str, max: usize) -> String {
    text.chars()
        .take(max)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

/// The model an item of the list stands for.
fn path_of(item: &PaletteItem) -> &str {
    item.id.strip_prefix(MODEL_ID).unwrap_or(&item.id)
}

/// The JSON of one model found: what [`catalog_json`] gives for a road item, with its category, classes, name,
/// description, mod and height.
fn found_json(road: Option<&PieceCatalog>, general: Option<&Read>, item: &PaletteItem) -> Value {
    let path = path_of(item);
    let model = general.and_then(|read| read.catalog.model(path));
    let mut value = match road {
        Some(road) => catalog_json(road, path, &item.group),
        None => json!({"path": path}),
    };
    if let (Some(model), Some(object)) = (model, value.as_object_mut()) {
        // a general model has the size of its box; a road piece keeps the footprint of the road catalogue
        if object.get("footprint").is_none_or(Value::is_null) {
            let [width, height, length] = model.bounds.size().map(f64::from);
            // around the point `model_place` puts the model on
            let outline = box_outline(model, has_own_origin(road, None, path))
                .iter()
                .map(|&(x, y)| json!([centimetres(x), centimetres(y)]))
                .collect::<Vec<_>>();
            object.insert("group".to_string(), json!(plain(&item.group, NAME_CHARS)));
            object.insert("length_m".to_string(), json!(centimetres(length)));
            object.insert("width_m".to_string(), json!(centimetres(width)));
            object.insert("height_m".to_string(), json!(centimetres(height)));
            object.insert("footprint".to_string(), json!(outline));
        }
    }
    let meta = item.meta.as_ref();
    let category = meta.map_or_else(
        || "Roads".to_string(),
        |meta| plain(&category_name(&meta.category), NAME_CHARS),
    );
    let classes: Vec<String> = meta
        .map(|meta| {
            meta.classes
                .iter()
                .take(RESULT_CLASSES)
                .map(|class| plain(class, NAME_CHARS))
                .collect()
        })
        .unwrap_or_default();
    if let Some(object) = value.as_object_mut() {
        object.insert("name".to_string(), json!(plain(&item.name, NAME_CHARS)));
        object.insert("category".to_string(), json!(category));
        object.insert("classes".to_string(), json!(classes));
        object.insert(
            "description".to_string(),
            json!(
                meta.and_then(|meta| meta.description.as_deref())
                    .map(|text| plain(text, DESCRIPTION_CHARS))
            ),
        );
        object.insert(
            "mod".to_string(),
            json!(
                meta.and_then(|meta| meta.mod_name.as_deref())
                    .map(|name| plain(name, NAME_CHARS))
            ),
        );
    }
    value
}

/// The models that match `query`, the road items and the general models in the order of the editor's list: the first
/// `limit` of them and how many there are. An empty query lists every model by path.
#[must_use]
pub fn search(
    road: Option<&PieceCatalog>,
    general: Option<&Read>,
    query: &str,
    limit: usize,
) -> (Vec<Value>, usize) {
    let road_items = road.map_or_else(Vec::new, |road| {
        agent_road_items(
            road,
            &catalog_entries(road),
            general.map(|read| &read.catalog),
        )
    });
    let taken: BTreeSet<String> = road_items
        .iter()
        .map(|item| path_of(item).to_ascii_lowercase())
        .collect();
    let others: BTreeMap<&str, &Arc<PaletteItem>> = general
        .map(|read| {
            read.items
                .iter()
                .filter(|item| !taken.contains(path_of(item)))
                // a path that a client could not write back cannot be placed
                .filter(|item| !path_of(item).chars().any(char::is_control))
                .map(|item| (path_of(item), item))
                .collect()
        })
        .unwrap_or_default();
    let mut found: Vec<Arc<PaletteItem>>;
    if query.split_whitespace().next().is_none() {
        found = road_items.into_iter().map(Arc::new).collect();
        found.extend(others.values().map(|item| Arc::clone(item)));
        found.sort_by(|a, b| path_of(a).cmp(path_of(b)));
    } else {
        found = filter(&road_items, query)
            .into_iter()
            .map(|item| Arc::new(item.clone()))
            .collect();
        let mut hits: Vec<Arc<PaletteItem>> = general
            .map(|read| {
                read.catalog
                    .search(query, usize::MAX)
                    .into_iter()
                    .filter_map(|model| {
                        others.get(model.path.as_str()).map(|item| Arc::clone(item))
                    })
                    .collect()
            })
            .unwrap_or_default();
        by_group(&mut hits);
        merge_groups(&mut found, hits, query);
    }
    let total = found.len();
    let models = found
        .iter()
        .take(limit)
        .map(|item| {
            let of_road = road.filter(|_| taken.contains(&path_of(item).to_ascii_lowercase()));
            found_json(of_road, general, item)
        })
        .collect();
    (models, total)
}

/// The height a placed model stands at, from the metres a tool got: on the ground, or that far above it.
#[must_use]
pub fn height_of(metres: Option<f64>) -> HeightMode {
    metres.map_or(HeightMode::Ground, HeightMode::Offset)
}
