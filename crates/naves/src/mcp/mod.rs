// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The MCP server (`naves mcp <dir>`): the project, the heightmap, top-down renders and the build for AI
//! clients, over standard input and output (local only).
//!
//! Requests are untrusted input: paths and values go through [`naves_core::project::Project::with_value`],
//! the render request is validated by `naves-core`, nothing panics, and failures are tool errors with a
//! message, never a dead server. Blocking work (DEM reading, rendering, building) runs on the blocking
//! thread pool.

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use base64::Engine as _;
use naves_core::catalog::{PieceCatalog, model_key};
use naves_core::heightmap::{Heightmap, MapGeo};
use naves_core::imagery::TileImagery;
use naves_core::imagery::catalog::{SourceKind, catalog, options_for, user_catalog_path};
use naves_core::render::{
    LayerData, MapLayer, Overlay, RenderRequest, composite, render_layer, render_topdown,
};

use naves_core::edits::{
    By, Earthwork, EditsError, ElementId, Height, MAX_LISTED_WAYS, NewBridge, NewGroundArea,
    NewGroundStroke, NewModel, NewObjectEdit, NewShape, NewStroke, NodeIndex, ObjectAction,
    WayAction, WayEdits,
};
use naves_core::objects::ObjectId;
use naves_core::osm::OsmWay;
use naves_core::validate::Rule;
use naves_export::build::BuildOutput;
use naves_export::catalog_read::in_road_catalog_folder;
use naves_export::generate::{Generated, Source};
use naves_export::imagery_fetch::FetchRequest;
use naves_export::transform::built_upright;
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::tool::ToolCallContext;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation,
    ServerCapabilities,
};
use rmcp::service::{RequestContext, RoleServer};
use rmcp::{
    ErrorData as McpError, ServerHandler, ServiceExt, schemars, tool, tool_handler, tool_router,
};
use serde::Deserialize;
use serde_json::json;

pub mod discovery;
pub mod editor;
pub mod endpoint;
pub mod ground;
pub mod host;
pub mod objects;
pub mod osm;
pub mod roads;
pub mod terrain;
use editor::{ViewState, ViewTarget};
use host::{
    BuiltRoads, Host, MapData, MapNeeds, ModelLocator, StandaloneHost, ToolLocator, blocking,
    still_made,
};

/// Widest picture `render_topdown` returns.
const MAX_RENDER_WIDTH: u32 = 2048;

/// Arguments of `project_set`.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct SetParams {
    /// Dotted path of the field, for example `scale.height` or `sources.dem`.
    path: String,
    /// The new value as JSON.
    value: serde_json::Value,
}

/// Overlay of `render_topdown`.
#[derive(Debug, Clone, Copy, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum OverlayArg {
    /// Shaded relief.
    Hillshade,
    /// Slope colours.
    Slope,
    /// Grey by height.
    Height,
    /// The ground class of every cell.
    Surface,
    /// The satellite or aerial imagery of sources.imagery; ground without imagery is checkered.
    Imagery,
}

impl From<OverlayArg> for Overlay {
    fn from(arg: OverlayArg) -> Self {
        match arg {
            OverlayArg::Hillshade => Overlay::Hillshade,
            OverlayArg::Slope => Overlay::Slope,
            OverlayArg::Height => Overlay::Height,
            OverlayArg::Surface => Overlay::Surface,
            OverlayArg::Imagery => Overlay::Imagery,
        }
    }
}

/// Arguments of `render_topdown`.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct RenderParams {
    /// West edge in map metres.
    x0: f64,
    /// South edge in map metres.
    y0: f64,
    /// East edge in map metres.
    x1: f64,
    /// North edge in map metres.
    y1: f64,
    /// Output width in pixels (at most 2048); the height follows from the rectangle.
    px: u32,
    /// What to draw.
    overlay: OverlayArg,
    /// Layers to draw over it, by id: `terrain_changes`, `too_steep_to_walk`, `roads`, `paths`, `drivable`. The road
    /// layers generate the roads, which needs the DayZ Server install. Drawn in a fixed order.
    layers: Option<Vec<String>>,
}

/// What the generation of `roads` warned about.
fn warnings_of(roads: Option<&Generated>) -> &[String] {
    roads.map(|r| r.warnings.as_slice()).unwrap_or_default()
}

/// Arguments of `validation_list`.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ValidationParams {
    /// Only the violations of this rule, for example `road_not_drivable`.
    rule: Option<String>,
}

/// Arguments of `imagery_fetch`.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct FetchParams {
    /// The id of a source from `imagery_options`. Only catalogue ids are accepted, never an address.
    id: String,
    /// First day of the search for scenes, `YYYY-MM-DD` (needs `to`).
    from: Option<String>,
    /// Last day of the search for scenes, `YYYY-MM-DD` (needs `from`).
    to: Option<String>,
}

/// Arguments of `view_go`: a rectangle (`x0, y0, x1, y1`) or a point (`x, y`).
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ViewGoParams {
    /// West edge of the rectangle to show, map metres.
    x0: Option<f64>,
    /// South edge of the rectangle to show.
    y0: Option<f64>,
    /// East edge of the rectangle to show.
    x1: Option<f64>,
    /// North edge of the rectangle to show.
    y1: Option<f64>,
    /// Metres east of the point to centre on (keeps the zoom).
    x: Option<f64>,
    /// Metres north of the point to centre on.
    y: Option<f64>,
}

impl ViewGoParams {
    /// The target: exactly the four of the rectangle or exactly the two of the point, all finite.
    fn target(&self) -> Result<ViewTarget, String> {
        match (self.x0, self.y0, self.x1, self.y1, self.x, self.y) {
            (Some(x0), Some(y0), Some(x1), Some(y1), None, None) => {
                // finite corners can still have an infinite width or height
                let sizes = [x1 - x0, y1 - y0];
                if ![x0, y0, x1, y1].iter().chain(&sizes).all(|v| v.is_finite())
                    || x0 >= x1
                    || y0 >= y1
                {
                    return Err("the rectangle is empty or not finite".to_string());
                }
                Ok(ViewTarget::Rect { x0, y0, x1, y1 })
            }
            (None, None, None, None, Some(x), Some(y)) => {
                if !x.is_finite() || !y.is_finite() {
                    return Err("the point is not finite".to_string());
                }
                Ok(ViewTarget::Point { x, y })
            }
            _ => Err("give x0, y0, x1, y1 or x, y".to_string()),
        }
    }
}

/// The server state.
#[derive(Clone)]
pub struct NavesMcp {
    host: Arc<Host>,
    tool_router: ToolRouter<Self>,
}

fn success(text: String) -> CallToolResult {
    CallToolResult::success(vec![ContentBlock::text(text)])
}

fn failure(text: impl Into<String>) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(with_tool_hint(&text.into()))])
}

/// `message` with the fixes that name the command line (`naves osm import`) also naming the tool that does the
/// same for an agent.
pub(crate) fn with_tool_hint(message: &str) -> String {
    if message.contains("osm_import tool") {
        return message.to_string();
    }
    message
        .replace(
            "`naves osm import --refresh`",
            "`naves osm import --refresh` (or the osm_import tool with refresh true)",
        )
        .replace(
            "`naves osm import`",
            "`naves osm import` (or the osm_import tool)",
        )
}

/// The way `id` as it is now (second) and as it was before any edit (first): the extract's way for an OSM id,
/// the way as drawn for a user id. Refuses an unknown way, one that is not a road (the source also holds
/// streams and rivers) and one whose edit deletes it with `deleted`.
fn find_way<'a>(
    edits: &WayEdits,
    source: &'a Source,
    id: ElementId,
    deleted: &'static str,
) -> Result<(&'a OsmWay, &'a OsmWay), EditsError> {
    if edits
        .ways
        .iter()
        .any(|w| w.id == id && w.action == WayAction::Delete)
    {
        return Err(roads::refused(id, deleted));
    }
    let current = id
        .raw()
        .and_then(|raw| roads::way_by_raw(&source.ways, raw))
        .ok_or_else(|| roads::refused(id, "is unknown"))?;
    if !current.tags.contains_key("highway") {
        return Err(roads::refused(id, "is not a road"));
    }
    let original = if id.is_user() {
        current
    } else {
        roads::way_by_raw(&source.extract, current.id)
            .ok_or_else(|| roads::refused(id, "is unknown"))?
    };
    Ok((original, current))
}

/// The answer of an edit that returns a way: the way as it is after it.
fn road_result(result: Result<(ElementId, Arc<Source>), String>) -> CallToolResult {
    match result.and_then(|(id, source)| roads::way_json_of(&source, id)) {
        Ok(value) => json_text(&value),
        Err(e) => failure(e),
    }
}

fn json_text(value: &serde_json::Value) -> CallToolResult {
    success(value.to_string())
}

/// The tools that go on when their call is cancelled: they write files the project has to be told of afterwards.
const TO_THE_END: [&str; 2] = ["imagery_fetch", "osm_import"];

/// What `objects_list` notes when the host has no build to take the spans from.
const SPANS_WITHOUT_BUILD: &str = "build the roads to list the bridges";

/// What `object_edit` needs and does not have: the objects of a build.
const NO_OBJECTS: &str =
    "the objects of the last build are needed: build the roads first (roads_stats, or Ctrl+R)";

/// What `bridge_replace` needs and does not have: the spans of a build.
const NO_SPANS: &str =
    "the bridges of the last build are needed: build the roads first (roads_stats, or Ctrl+R)";

/// The refusal of an edit on an entry that is not a way, worded as the edit API words its own: what it is, and the
/// problem.
fn invalid(what: &str, problem: &'static str) -> EditsError {
    EditsError::Invalid {
        what: what.to_string(),
        problem,
    }
}

/// Whether only the road catalogue can say that `model` takes `tilt` (pitch and roll): there is a tilt, and the model
/// lies in the catalogue's folders.
fn needs_catalog(model: &str, tilt: (f64, f64)) -> bool {
    tilt != (0.0, 0.0) && in_road_catalog_folder(&model_key(model))
}

/// Refuses a pitch or roll for a model the build stands upright. `catalog` is what the call read where
/// [`needs_catalog`] asked for it, before it had the file to itself.
fn check_tilt(
    what: &str,
    catalog: Option<&Result<Arc<PieceCatalog>, String>>,
    model: &str,
    tilt: (f64, f64),
) -> Result<(), EditsError> {
    let known = catalog.and_then(|catalog| catalog.as_deref().ok());
    if tilt != (0.0, 0.0) && built_upright(known, model) {
        return Err(invalid(
            what,
            "pitch_deg and roll_deg: a house, road part, junction, bridge or panel is built upright; leave them out or \
             set them to 0",
        ));
    }
    if !needs_catalog(model, tilt) {
        return Ok(());
    }
    match catalog {
        Some(Ok(_)) => Ok(()),
        Some(Err(error)) => Err(invalid(
            &format!("{what}: {error}"),
            "pitch_deg and roll_deg: the road catalogue is needed to tell whether this model can be turned",
        )),
        None => Err(invalid(
            what,
            "pitch_deg and roll_deg: the model was changed while the call ran; call again",
        )),
    }
}

/// The map point `point` as `(lat, lon)` in the map of `source`.
///
/// # Errors
/// The point is not finite, is outside the map or cannot be projected.
fn geo_point(source: &Source, what: &str, point: [f64; 2]) -> Result<(f64, f64), EditsError> {
    let [x, y] = point;
    let size = source.map_size_m;
    if !x.is_finite() || !y.is_finite() {
        return Err(invalid(what, "a point is not a finite number"));
    }
    if !(0.0..=size).contains(&x) || !(0.0..=size).contains(&y) {
        return Err(invalid(what, "a point is outside the map"));
    }
    source
        .frame
        .to_geo(x, y)
        .map_err(|_| invalid(what, "a point cannot be projected"))
}

/// The map points `points` as `(lat, lon)` in the map of `source`.
///
/// # Errors
/// As [`geo_point`].
fn geo_points(
    source: &Source,
    what: &str,
    points: &[[f64; 2]],
) -> Result<Vec<(f64, f64)>, EditsError> {
    points
        .iter()
        .map(|&point| geo_point(source, what, point))
        .collect()
}

/// The rectangle the list tools take: four finite corners with `x0 < x1` and `y0 < y1`.
fn rect_of(params: &roads::RectParams) -> Result<(f64, f64, f64, f64), String> {
    let finite = [params.x0, params.y0, params.x1, params.y1]
        .iter()
        .all(|v| v.is_finite());
    if !finite || params.x1 <= params.x0 || params.y1 <= params.y0 {
        return Err("the bounds must be finite with x0 < x1 and y0 < y1".to_string());
    }
    Ok((params.x0, params.y0, params.x1, params.y1))
}

/// How many entries a list tool may return: 1 up to 1000, the maximum being the default.
fn listed(limit: Option<u32>) -> Result<usize, String> {
    if limit == Some(0) {
        return Err("the limit must be at least 1".to_string());
    }
    Ok(limit
        .and_then(|l| usize::try_from(l).ok())
        .map_or(MAX_LISTED_WAYS, |l| l.min(MAX_LISTED_WAYS)))
}

/// The first `limit` of `items`; `more` says whether there were more.
fn capped<T>(items: impl Iterator<Item = T>, limit: usize, more: &mut bool) -> Vec<T> {
    let mut out: Vec<T> = items.take(limit + 1).collect();
    if out.len() > limit {
        out.truncate(limit);
        *more = true;
    }
    out
}

/// Whether the entry at `at` (degrees) lies in `rect` (map metres).
fn in_rect(source: &Source, at: (f64, f64), rect: (f64, f64, f64, f64)) -> bool {
    let Ok((x, y)) = source.frame.to_map(at.0, at.1) else {
        return false;
    };
    let (x0, y0, x1, y1) = rect;
    x.is_finite() && y.is_finite() && x >= x0 && x <= x1 && y >= y0 && y <= y1
}

/// Whether the map position `at` (metres) lies in `rect` (map metres).
fn in_rect_metres(at: (f64, f64), rect: (f64, f64, f64, f64)) -> bool {
    let (x0, y0, x1, y1) = rect;
    at.0.is_finite() && at.1.is_finite() && at.0 >= x0 && at.0 <= x1 && at.1 >= y0 && at.1 <= y1
}

/// The JSON of an edit that returns one entry, or why it was not made.
fn entry_result(result: Result<(serde_json::Value, Arc<Source>), String>) -> CallToolResult {
    match result {
        Ok((value, _)) => json_text(&value),
        Err(e) => failure(e),
    }
}

/// The layers a request can name: every layer with a picture. The trees are marks of the editor, not a picture.
fn pictured_layers() -> impl Iterator<Item = MapLayer> {
    MapLayer::ALL
        .iter()
        .copied()
        .filter(|layer| *layer != MapLayer::Trees)
}

/// The layers named in a request, in the order they are drawn.
fn parse_layers(ids: Option<&[String]>) -> Result<Vec<MapLayer>, String> {
    let Some(ids) = ids else {
        return Ok(Vec::new());
    };
    for id in ids {
        if !pictured_layers().any(|l| l.id() == id) {
            let known: Vec<&str> = pictured_layers().map(MapLayer::id).collect();
            return Err(format!(
                "unknown layer {id:?}; the layers are: {}",
                known.join(", ")
            ));
        }
    }
    Ok(pictured_layers()
        .filter(|l| ids.iter().any(|id| id == l.id()))
        .collect())
}

/// Whether a layer is drawn from the generated roads.
fn needs_roads(layer: MapLayer) -> bool {
    matches!(
        layer,
        MapLayer::Roads
            | MapLayer::Paths
            | MapLayer::Objects
            | MapLayer::Drivable
            | MapLayer::TerrainChanges
    )
}

#[tool_router]
impl NavesMcp {
    /// A server for the data of `host`.
    pub fn new(host: Host) -> Self {
        let mut tool_router = Self::tool_router();
        if matches!(host, Host::Standalone(_)) {
            // what the editor shows has no meaning without an editor
            tool_router.remove_route("view_get");
            tool_router.remove_route("view_go");
        }
        Self {
            host: Arc::new(host),
            tool_router,
        }
    }

    /// The heightmap of the saved project, computed again only when the project file has changed.
    async fn heightmap(&self) -> Result<Arc<Heightmap>, String> {
        Ok(self.host.map(MapNeeds::default()).await?.heightmap)
    }

    #[tool(
        description = "The guide to this editor, its project, its data and its tools: what Náves is, the project folder and naves.toml, the coordinates, where the OpenStreetMap, elevation and imagery data comes from, the levels and the layers, and the tools by what they are for (each tool's details are in its own description). Call it first. Takes no arguments."
    )]
    async fn guide(&self) -> Result<CallToolResult, McpError> {
        Ok(success(self.host.guide().to_string()))
    }

    #[tool(
        description = "The project (naves.toml) as JSON: name, area, scales, grid sizes, sources and chosen mods."
    )]
    async fn project_get(&self) -> Result<CallToolResult, McpError> {
        Ok(match self.host.project().await {
            Ok(project) => match serde_json::to_value(&project) {
                Ok(value) => json_text(&value),
                Err(e) => failure(e.to_string()),
            },
            Err(e) => failure(e),
        })
    }

    #[tool(
        description = "Set one field of the project, for example path \"scale.height\" and value 0.75. The value is validated like a project file; an invalid value is an error and naves.toml stays as it was. Returns the new project."
    )]
    async fn project_set(
        &self,
        Parameters(params): Parameters<SetParams>,
    ) -> Result<CallToolResult, McpError> {
        let result = self.host.set_project_value(params.path, params.value).await;
        Ok(match result {
            Ok(project) => match serde_json::to_value(&project) {
                Ok(value) => json_text(&value),
                Err(e) => failure(e.to_string()),
            },
            Err(e) => failure(e),
        })
    }

    #[tool(
        description = "Statistics of the heightmap: lowest and highest height in metres, vertices per side, vertex distance and map size in metres. Needs DEM files in sources.dem."
    )]
    async fn heightmap_stats(&self) -> Result<CallToolResult, McpError> {
        Ok(match self.heightmap().await {
            Ok(hm) => {
                let (min, max) = hm.min_max();
                json_text(&json!({
                    "min": min,
                    "max": max,
                    "size": hm.size,
                    "cell_m": hm.cell_m,
                    "map_size_m": f64::from(hm.size) * f64::from(hm.cell_m),
                }))
            }
            Err(e) => failure(e),
        })
    }

    #[tool(
        description = "A top-down PNG of a rectangle of the map (north up). x0,y0 is the south-west and x1,y1 the north-east corner in map metres from the south-west corner of the map; px is the width in pixels (at most 2048); overlay is hillshade, slope, height, surface (the ground classes grass, rock, forest and soil in their satellite colours) or imagery (the merged images of sources.imagery, ground without imagery checkered)."
    )]
    async fn render_topdown(
        &self,
        Parameters(params): Parameters<RenderParams>,
    ) -> Result<CallToolResult, McpError> {
        let layers = match parse_layers(params.layers.as_deref()) {
            Ok(layers) => layers,
            Err(e) => return Ok(failure(e)),
        };
        let wants_surfaces = matches!(params.overlay, OverlayArg::Surface);
        let wants_imagery = matches!(params.overlay, OverlayArg::Imagery);
        let wants_roads = layers.iter().any(|l| needs_roads(*l));
        let MapData {
            project,
            heightmap: hm,
            surfaces,
            imagery,
            roads,
        } = match self
            .host
            .map(MapNeeds {
                surfaces: wants_surfaces,
                imagery: wants_imagery,
                roads: wants_roads,
            })
            .await
        {
            Ok(map) => map,
            Err(e) => return Ok(failure(e)),
        };
        let request = RenderRequest {
            x0: params.x0,
            y0: params.y0,
            x1: params.x1,
            y1: params.y1,
            px: params.px.min(MAX_RENDER_WIDTH),
            overlay: params.overlay.into(),
        };
        let png = blocking(move || -> Result<Vec<u8>, String> {
            let tile_imagery = imagery.as_deref().map(|loaded| TileImagery {
                composite: &loaded.composite,
                project: &project,
            });
            let mut image =
                render_topdown(&hm, &request, surfaces.as_deref(), tile_imagery.as_ref())
                    .map_err(|e| e.to_string())?;
            let data = match roads.as_deref() {
                Some(roads) => LayerData {
                    heightmap: &roads.heightmap,
                    base: Some(&roads.dem),
                    features: &roads.features,
                    pieces: &roads.pieces,
                    objects: &roads.footprints,
                },
                None => LayerData::new(&hm),
            };
            for layer in &layers {
                let over = render_layer(*layer, &data, &request).map_err(|e| e.to_string())?;
                image = composite(&image, &over);
            }
            let mut bytes = Cursor::new(Vec::new());
            image
                .write_to(&mut bytes, image::ImageFormat::Png)
                .map_err(|e| e.to_string())?;
            Ok(bytes.into_inner())
        })
        .await;
        Ok(match png.and_then(|r| r) {
            Ok(bytes) => CallToolResult::success(vec![ContentBlock::image(
                base64::engine::general_purpose::STANDARD.encode(bytes),
                "image/png",
            )]),
            Err(e) => failure(e),
        })
    }

    #[tool(
        description = "The roads and paths (OpenStreetMap ways with a highway tag, edits applied) that touch a rectangle of the map in map metres: id, origin (osm, edited, new), tags and points. At most 1000 ways (limit), `more` is true when there are more. A way that crosses the edge of the map can have points outside it (0..map size); cut such points at the edge before road_modify, which refuses points outside the map."
    )]
    async fn roads_list(
        &self,
        Parameters(params): Parameters<roads::RectParams>,
    ) -> Result<CallToolResult, McpError> {
        let rect = match rect_of(&params) {
            Ok(rect) => rect,
            Err(e) => return Ok(failure(e)),
        };
        let limit = match listed(params.limit) {
            Ok(limit) => limit,
            Err(e) => return Ok(failure(e)),
        };
        let source = match self.host.source().await {
            Ok(source) => source,
            Err(e) => return Ok(failure(e)),
        };
        let listed = blocking(move || {
            let (edited, moved) = roads::edit_sets(&source);
            let mut ways = Vec::new();
            let mut more = false;
            for way in &source.ways.ways {
                if !way.tags.contains_key("highway") {
                    continue;
                }
                let points: Vec<(f64, f64)> = way
                    .points
                    .iter()
                    .filter_map(|&(lat, lon)| source.frame.to_map(lat, lon).ok())
                    .filter(|(x, y)| x.is_finite() && y.is_finite())
                    .collect();
                if !roads::touches(&points, rect) {
                    continue;
                }
                if ways.len() == limit {
                    more = true;
                    break;
                }
                ways.push(roads::way_json(&source, way, &edited, &moved));
            }
            json!({"ways": ways, "more": more})
        })
        .await;
        Ok(match listed {
            Ok(value) => json_text(&value),
            Err(e) => failure(e),
        })
    }

    #[tool(
        description = "Adds a road or path: `points` are [x, y] in map metres (at least two, at most 2000, inside the map), `tags` the OpenStreetMap tags (a highway tag is required). A point within 5 cm of an existing node is that node, so the road joins what it touches; a junction point that is moved leaves the other roads where they were, so keep junction points unchanged to stay joined. The edit is written to edits/ways.toml at once; there is no undo here. Returns the new way as roads_list shows it. A build is needed before the roads in the game change."
    )]
    async fn road_add(
        &self,
        Parameters(params): Parameters<roads::AddParams>,
    ) -> Result<CallToolResult, McpError> {
        let points = roads::tuples(&params.points);
        let tags = params.tags;
        let result = self
            .host
            .edit_ways("Added a way".to_string(), move |edits, source| {
                let index = NodeIndex::new(&source.ways, &source.frame);
                edits.add_line(&index, &source.frame, tags, &points, By::Ai)
            })
            .await;
        Ok(road_result(result))
    }

    #[tool(
        description = "Changes the tags and/or the line of a road, by the id roads_list gives. What is left out stays as it is; `tags` replace all tags (a highway tag is required), `points` are [x, y] in map metres. A point within 5 cm of an existing node is that node; a junction point that is moved leaves the other roads where they were, so keep junction points unchanged to stay joined. Written to edits/ways.toml at once; no undo here. Returns the way as roads_list shows it."
    )]
    async fn road_modify(
        &self,
        Parameters(params): Parameters<roads::ModifyParams>,
    ) -> Result<CallToolResult, McpError> {
        let id = match roads::parse_id(&params.id) {
            Ok(id) => id,
            Err(e) => return Ok(failure(e)),
        };
        let points = params.points.as_deref().map(roads::tuples);
        let tags = params.tags;
        let result = self
            .host
            .edit_ways(format!("Changed way {id}"), move |edits, source| {
                let (original, current) =
                    find_way(edits, source, id, "is deleted; road_reset brings it back")?;
                let index = NodeIndex::new(&source.ways, &source.frame);
                edits.modify_line(
                    &index,
                    &source.frame,
                    original,
                    current,
                    tags,
                    points.as_deref(),
                    By::Ai,
                )?;
                Ok(id)
            })
            .await;
        Ok(road_result(result))
    }

    #[tool(
        description = "Deletes a road, by the id roads_list gives. A way of OpenStreetMap stays deleted until road_reset; a way that was added is gone for good. Written to edits/ways.toml at once; no undo here. Returns {\"deleted\": id}."
    )]
    async fn road_delete(
        &self,
        Parameters(params): Parameters<roads::IdParams>,
    ) -> Result<CallToolResult, McpError> {
        let id = match roads::parse_id(&params.id) {
            Ok(id) => id,
            Err(e) => return Ok(failure(e)),
        };
        let result = self
            .host
            .edit_ways(format!("Deleted way {id}"), move |edits, source| {
                let (original, _) = find_way(edits, source, id, "is already deleted")?;
                edits.delete_way(original, By::Ai)?;
                Ok(id)
            })
            .await;
        Ok(match result {
            Ok((id, _)) => json_text(&json!({"deleted": id.to_string()})),
            Err(e) => failure(e),
        })
    }

    #[tool(
        description = "Takes back the edit of a road, by the id roads_list gives: a way of OpenStreetMap is as OpenStreetMap has it again (moved nodes stay moved, they may belong to other roads), a way that was added is removed. Written to edits/ways.toml at once. Returns the way, or {\"removed\": id} for an added way."
    )]
    async fn road_reset(
        &self,
        Parameters(params): Parameters<roads::IdParams>,
    ) -> Result<CallToolResult, McpError> {
        let id = match roads::parse_id(&params.id) {
            Ok(id) => id,
            Err(e) => return Ok(failure(e)),
        };
        let result = self
            .host
            .edit_ways(
                format!("Reset way {id} to OpenStreetMap"),
                move |edits, source| {
                    let raw = id.raw();
                    let now = raw.and_then(|raw| roads::way_by_raw(&source.ways, raw));
                    let in_extract = raw.and_then(|raw| roads::way_by_raw(&source.extract, raw));
                    if now
                        .or(in_extract)
                        .is_some_and(|w| !w.tags.contains_key("highway"))
                    {
                        return Err(roads::refused(id, "is not a road"));
                    }
                    if !edits.ways.iter().any(|w| w.id == id) {
                        let problem = match (now, in_extract) {
                            (Some(way), _)
                                if way.nodes.iter().any(|&n| {
                                    edits.nodes.iter().any(|e| e.id.raw() == Some(n))
                                }) =>
                            {
                                "has no edit of its own; moved nodes stay moved"
                            }
                            (_, Some(_)) => "has no edit",
                            _ => "is unknown",
                        };
                        return Err(roads::refused(id, problem));
                    }
                    edits.reset_way(id);
                    Ok(id)
                },
            )
            .await;
        Ok(match result {
            // a drawn way, or an edit of an OpenStreetMap way that is not in the extract (any more)
            Ok((id, source))
                if id.is_user()
                    || id
                        .raw()
                        .and_then(|raw| roads::way_by_raw(&source.ways, raw))
                        .is_none() =>
            {
                json_text(&json!({"removed": id.to_string()}))
            }
            other => road_result(other),
        })
    }

    #[tool(
        description = "The brush strokes and earthwork shapes of edits/terrain.toml that touch a rectangle of the map in map metres: {shapes, strokes, more}, each entry as terrain_shape_add and terrain_stroke_add return it. Shapes come first, in the order of their ids. A shape's `attached` is null, or the way, model or bridge it belongs to."
    )]
    async fn terrain_list(
        &self,
        Parameters(params): Parameters<roads::RectParams>,
    ) -> Result<CallToolResult, McpError> {
        let rect = match rect_of(&params) {
            Ok(rect) => rect,
            Err(e) => return Ok(failure(e)),
        };
        let limit = match listed(params.limit) {
            Ok(limit) => limit,
            Err(e) => return Ok(failure(e)),
        };
        let source = match self.host.source().await {
            Ok(source) => source,
            Err(e) => return Ok(failure(e)),
        };
        let listed = blocking(move || {
            let mut more = false;
            let shapes: Vec<serde_json::Value> = capped(
                source
                    .terrain
                    .shapes
                    .iter()
                    .filter(|shape| roads::touches(&terrain::shape_points(&source, shape), rect))
                    .map(|shape| terrain::shape_json(&source, shape)),
                limit,
                &mut more,
            );
            let strokes: Vec<serde_json::Value> = capped(
                source
                    .terrain
                    .strokes
                    .iter()
                    .filter(|stroke| roads::touches(&terrain::stroke_points(&source, stroke), rect))
                    .map(|stroke| terrain::stroke_json(&source, stroke)),
                limit,
                &mut more,
            );
            json!({"shapes": shapes, "strokes": strokes, "more": more})
        })
        .await;
        Ok(match listed {
            Ok(value) => json_text(&value),
            Err(e) => failure(e),
        })
    }

    #[tool(
        description = "Adds an earthwork shape: `kind` is pad, cut, fill, mound or pit (an area, its outline three points or more) or ramp, ditch, embankment or terrace (a line, its centre line two points or more), `points` are [x, y] in map metres. `width_m` is the width of a line kind, in real metres; `target` the height of a pad, cut, fill or terrace as {\"offset\": metres} (relative to the ground) or {\"level\": metres} (above the datum); `from` and `to` the heights at the ends of a ramp; `height_m` the height of a mound or an embankment, the depth of a pit or a ditch; `blend_m` the width of the soft edge (default 10). `stage` is ground (before the roads, the default) or finish (after them). Written to edits/terrain.toml at once; there is no undo here. Returns the shape as terrain_list shows it."
    )]
    async fn terrain_shape_add(
        &self,
        Parameters(params): Parameters<terrain::ShapeAddParams>,
    ) -> Result<CallToolResult, McpError> {
        let kind = match terrain::parse_kind(&params.kind) {
            Ok(kind) => kind,
            Err(e) => return Ok(failure(e)),
        };
        let stage = match terrain::stage_of(params.stage.as_deref()) {
            Ok(stage) => stage,
            Err(e) => return Ok(failure(e)),
        };
        let result = self
            .host
            .edit_terrain(
                "Added an earthwork shape".to_string(),
                move |edits, source| {
                    let what = "new shape";
                    let mut shape = NewShape {
                        kind,
                        ring: Vec::new(),
                        line: Vec::new(),
                        width_m: params.width_m,
                        target: params.target.map(Height::from),
                        from: params.from.map(Height::from),
                        to: params.to.map(Height::from),
                        height_m: params.height_m,
                        blend_m: params.blend_m.unwrap_or(terrain::DEFAULT_BLEND_M),
                        stage,
                        attached: None,
                        by: By::Ai,
                    };
                    terrain::set_points(&mut shape, geo_points(source, what, &params.points)?);
                    let id = edits.add_shape(shape)?;
                    let added = edits
                        .shapes
                        .iter()
                        .find(|shape| shape.id == id)
                        .ok_or_else(|| invalid(what, "internal error: the shape is missing"))?;
                    Ok(terrain::shape_json(source, added))
                },
            )
            .await;
        Ok(entry_result(result))
    }

    #[tool(
        description = "Changes an earthwork shape, by the id terrain_list gives. What is left out stays as it is: `kind`, `points` ([x, y] in map metres), `width_m`, `target`, `from`, `to`, `height_m`, `blend_m` and `stage`. A change that makes the shape invalid is refused and edits/terrain.toml stays as it was. Returns the shape as terrain_list shows it."
    )]
    async fn terrain_shape_change(
        &self,
        Parameters(params): Parameters<terrain::ShapeChangeParams>,
    ) -> Result<CallToolResult, McpError> {
        let kind = match params.kind.as_deref() {
            Some(text) => match terrain::parse_kind(text) {
                Ok(kind) => Some(kind),
                Err(e) => return Ok(failure(e)),
            },
            None => None,
        };
        let stage = match params.stage.as_deref() {
            Some(text) => match terrain::parse_stage(text) {
                Ok(stage) => Some(stage),
                Err(e) => return Ok(failure(e)),
            },
            None => None,
        };
        let result = self
            .host
            .edit_terrain(
                format!("Changed shape {}", params.id),
                move |edits, source| {
                    let what = format!("shape {}", params.id);
                    let shape = edits
                        .shapes
                        .iter()
                        .find(|shape| shape.id == params.id)
                        .cloned()
                        .ok_or_else(|| invalid(&what, "unknown shape"))?;
                    let new_kind = kind.unwrap_or(shape.kind);
                    let mut changed = terrain::new_shape_of(&shape, new_kind);
                    if let Some(stage) = stage {
                        changed.stage = stage;
                    }
                    if let Some(width_m) = params.width_m {
                        changed.width_m = Some(width_m);
                    }
                    if let Some(target) = params.target {
                        changed.target = Some(target.into());
                    }
                    if let Some(from) = params.from {
                        changed.from = Some(from.into());
                    }
                    if let Some(to) = params.to {
                        changed.to = Some(to.into());
                    }
                    if let Some(height_m) = params.height_m {
                        changed.height_m = Some(height_m);
                    }
                    if let Some(blend_m) = params.blend_m {
                        changed.blend_m = blend_m;
                    }
                    if let Some(points) = &params.points {
                        terrain::set_points(&mut changed, geo_points(source, &what, points)?);
                    } else if new_kind.is_area() != shape.kind.is_area() {
                        // the same points, in the field the new kind takes them in
                        let points: Vec<(f64, f64)> = if shape.kind.is_area() {
                            shape.ring.clone()
                        } else {
                            shape.line.clone()
                        };
                        terrain::set_points(&mut changed, points);
                    }
                    edits.replace_shape(params.id, changed)?;
                    let changed = edits
                        .shapes
                        .iter()
                        .find(|shape| shape.id == params.id)
                        .ok_or_else(|| invalid(&what, "internal error: the shape is missing"))?;
                    Ok(terrain::shape_json(source, changed))
                },
            )
            .await;
        Ok(entry_result(result))
    }

    #[tool(
        description = "Adds a brush stroke: `tool` is raise, lower, smooth or flatten, `points` the path of the brush ([x, y] in map metres, one point or more), `radius_m` its radius (0.5 to 500), `strength` metres at the centre of a raise or a lower stroke (0.01 to 50) or the share of a smooth or flatten stroke (0.01 to 1). `stage` is ground (before the roads, the default) or finish (after them). Written to edits/terrain.toml at once; there is no undo here. Returns the stroke as terrain_list shows it."
    )]
    async fn terrain_stroke_add(
        &self,
        Parameters(params): Parameters<terrain::StrokeParams>,
    ) -> Result<CallToolResult, McpError> {
        let tool = match terrain::parse_tool(&params.tool) {
            Ok(tool) => tool,
            Err(e) => return Ok(failure(e)),
        };
        let stage = match terrain::stage_of(params.stage.as_deref()) {
            Ok(stage) => stage,
            Err(e) => return Ok(failure(e)),
        };
        let result = self
            .host
            .edit_terrain("Added a brush stroke".to_string(), move |edits, source| {
                let what = "new stroke";
                let stroke = NewStroke {
                    tool,
                    points: geo_points(source, what, &params.points)?,
                    radius_m: params.radius_m,
                    strength: params.strength,
                    stage,
                    by: By::Ai,
                };
                let id = edits.add_stroke(stroke)?;
                let added = edits
                    .strokes
                    .iter()
                    .find(|stroke| stroke.id == id)
                    .ok_or_else(|| invalid(what, "internal error: the stroke is missing"))?;
                Ok(terrain::stroke_json(source, added))
            })
            .await;
        Ok(entry_result(result))
    }

    #[tool(
        description = "Deletes a brush stroke or an earthwork shape, by the id terrain_list gives. Written to edits/terrain.toml at once; no undo here. Returns {\\\"deleted\\\": id}."
    )]
    async fn terrain_delete(
        &self,
        Parameters(params): Parameters<terrain::IdParams>,
    ) -> Result<CallToolResult, McpError> {
        let id = params.id;
        let result = self
            .host
            .edit_terrain(
                format!("Deleted terrain edit {id}"),
                move |edits, _source| edits.delete(id).map(|()| id),
            )
            .await;
        Ok(match result {
            Ok((id, _)) => json_text(&json!({ "deleted": id })),
            Err(e) => failure(e),
        })
    }

    #[tool(
        description = "The ground cover of edits/ground.toml that touches a rectangle of the map in map metres: {areas, strokes, more}, each entry as ground_area_add and ground_stroke_add return it. Areas come first, in the order of their ids. `class` is null when the edit keeps the class of the cells and `edge_m` is null when it keeps their soft edge. A rectangle that touches nothing lists nothing."
    )]
    async fn ground_list(
        &self,
        Parameters(params): Parameters<roads::RectParams>,
    ) -> Result<CallToolResult, McpError> {
        let rect = match rect_of(&params) {
            Ok(rect) => rect,
            Err(e) => return Ok(failure(e)),
        };
        let limit = match listed(params.limit) {
            Ok(limit) => limit,
            Err(e) => return Ok(failure(e)),
        };
        let source = match self.host.source().await {
            Ok(source) => source,
            Err(e) => return Ok(failure(e)),
        };
        // a stroke paints its radius around its line: one that passes outside the rectangle may still paint in it
        let scale = match self.host.project().await {
            Ok(project) => project.scale.horizontal,
            Err(e) => return Ok(failure(e)),
        };
        let listed = blocking(move || {
            let mut more = false;
            let areas: Vec<serde_json::Value> = capped(
                source
                    .ground
                    .areas
                    .iter()
                    .filter(|area| roads::touches(&ground::area_points(&source, area), rect))
                    .map(|area| ground::area_json(&source, area)),
                limit,
                &mut more,
            );
            let strokes: Vec<serde_json::Value> = capped(
                source
                    .ground
                    .strokes
                    .iter()
                    .filter(|stroke| {
                        let r = stroke.radius_m * scale;
                        let (x0, y0, x1, y1) = rect;
                        roads::touches(
                            &ground::stroke_points(&source, stroke),
                            (x0 - r, y0 - r, x1 + r, y1 + r),
                        )
                    })
                    .map(|stroke| ground::stroke_json(&source, stroke)),
                limit,
                &mut more,
            );
            json!({"areas": areas, "strokes": strokes, "more": more})
        })
        .await;
        Ok(match listed {
            Ok(value) => json_text(&value),
            Err(e) => failure(e),
        })
    }

    #[tool(
        description = "Paints a ground stroke: `points` is the path of the brush ([x, y] in map metres, one point or more), `radius_m` its radius in real metres (0.5 to 500), `class` the ground class to paint (grass, rock, forest_conifer, soil, tarmac, meadow, scrub, farmland, orchard, forest_deciduous, settlement, water_bed, snow, sand) or \"auto\" to put back the class the map decided, `edge_m` the width of the soft edge in map metres (0 to 32) or \"auto\" for the project's width. A stroke needs `class`, `edge_m` or both; what is left out keeps what the cells have. Written to edits/ground.toml at once; there is no undo here. Returns the stroke as ground_list shows it."
    )]
    async fn ground_stroke_add(
        &self,
        Parameters(params): Parameters<ground::StrokeAddParams>,
    ) -> Result<CallToolResult, McpError> {
        let class = match ground::class_of(params.class.as_deref()) {
            Ok(class) => class,
            Err(e) => return Ok(failure(e)),
        };
        let edge_m = ground::edge_of(params.edge_m);
        let result = self
            .host
            .edit_ground(
                "Painted a ground stroke".to_string(),
                move |edits, source| {
                    let what = "new stroke";
                    let stroke = NewGroundStroke {
                        points: geo_points(source, what, &params.points)?,
                        radius_m: params.radius_m,
                        class,
                        edge_m,
                        by: By::Ai,
                    };
                    let id = edits.add_stroke(stroke)?;
                    let added = edits
                        .strokes
                        .iter()
                        .find(|stroke| stroke.id == id)
                        .ok_or_else(|| invalid(what, "internal error: the stroke is missing"))?;
                    Ok(ground::stroke_json(source, added))
                },
            )
            .await;
        Ok(entry_result(result))
    }

    #[tool(
        description = "Paints an area of ground: `points` is the outline ([x, y] in map metres, three points or more, not closed), `class` the ground class to paint or \"auto\" to put back the class the map decided, `edge_m` the width of the soft edge in map metres (0 to 32) or \"auto\" for the project's width. An area needs `class`, `edge_m` or both. Written to edits/ground.toml at once; there is no undo here. Returns the area as ground_list shows it."
    )]
    async fn ground_area_add(
        &self,
        Parameters(params): Parameters<ground::AreaAddParams>,
    ) -> Result<CallToolResult, McpError> {
        let class = match ground::class_of(params.class.as_deref()) {
            Ok(class) => class,
            Err(e) => return Ok(failure(e)),
        };
        let edge_m = ground::edge_of(params.edge_m);
        let result = self
            .host
            .edit_ground("Painted a ground area".to_string(), move |edits, source| {
                let what = "new area";
                let area = NewGroundArea {
                    ring: geo_points(source, what, &params.points)?,
                    class,
                    edge_m,
                    by: By::Ai,
                };
                let id = edits.add_area(area)?;
                let added = edits
                    .areas
                    .iter()
                    .find(|area| area.id == id)
                    .ok_or_else(|| invalid(what, "internal error: the area is missing"))?;
                Ok(ground::area_json(source, added))
            })
            .await;
        Ok(entry_result(result))
    }

    #[tool(
        description = "Changes a painted area of ground, by the id ground_list gives. What is left out stays as it is: `points` ([x, y] in map metres, the outline), `class` (a ground class id or \"auto\") and `edge_m` (map metres 0 to 32, or \"auto\"). A change that makes the area invalid is refused and edits/ground.toml stays as it was. Returns the area as ground_list shows it."
    )]
    async fn ground_area_change(
        &self,
        Parameters(params): Parameters<ground::AreaChangeParams>,
    ) -> Result<CallToolResult, McpError> {
        let class = match ground::class_of(params.class.as_deref()) {
            Ok(class) => class,
            Err(e) => return Ok(failure(e)),
        };
        let edge_m = ground::edge_of(params.edge_m);
        if class.is_none() && edge_m.is_none() && params.points.is_none() {
            return Ok(failure(
                "nothing to change: give `points`, `class`, `edge_m` or several of them"
                    .to_string(),
            ));
        }
        let result = self
            .host
            .edit_ground(
                format!("Changed ground area {}", params.id),
                move |edits, source| {
                    let what = format!("area {}", params.id);
                    let area = edits
                        .areas
                        .iter()
                        .find(|area| area.id == params.id)
                        .cloned()
                        .ok_or_else(|| invalid(&what, "unknown area"))?;
                    let mut changed = ground::new_area_of(&area);
                    if let Some(class) = class {
                        changed.class = Some(class);
                    }
                    if let Some(edge_m) = edge_m {
                        changed.edge_m = Some(edge_m);
                    }
                    if let Some(points) = &params.points {
                        changed.ring = geo_points(source, &what, points)?;
                    }
                    edits.replace_area(params.id, changed)?;
                    let changed = edits
                        .areas
                        .iter()
                        .find(|area| area.id == params.id)
                        .ok_or_else(|| invalid(&what, "internal error: the area is missing"))?;
                    Ok(ground::area_json(source, changed))
                },
            )
            .await;
        Ok(entry_result(result))
    }

    #[tool(
        description = "Deletes a painted ground stroke or area, by the id ground_list gives. Written to edits/ground.toml at once; no undo here. Returns {\"deleted\": id}."
    )]
    async fn ground_delete(
        &self,
        Parameters(params): Parameters<ground::IdParams>,
    ) -> Result<CallToolResult, McpError> {
        let id = params.id;
        let result = self
            .host
            .edit_ground(
                format!("Deleted ground edit {id}"),
                move |edits, _source| edits.delete(id).map(|()| id),
            )
            .await;
        Ok(match result {
            Ok((id, _)) => json_text(&json!({ "deleted": id })),
            Err(e) => failure(e),
        })
    }

    #[tool(
        description = "What edits/objects.toml places and replaces: the placed models, the edits of generated objects and the bridge replacements that touch a rectangle of the map in map metres, and the bridge spans of the last build, each with its id (the span a bridge_replace takes), its centre in map metres, its ways, its length and width. The buildings wanted back are listed whatever the rectangle: a wish has no place. The spans are empty with a note when the roads were not built yet. Contains {models, objects, bridges, wanted, spans, more}, and `note` when the spans are missing."
    )]
    async fn objects_list(
        &self,
        Parameters(params): Parameters<roads::RectParams>,
    ) -> Result<CallToolResult, McpError> {
        let rect = match rect_of(&params) {
            Ok(rect) => rect,
            Err(e) => return Ok(failure(e)),
        };
        let limit = match listed(params.limit) {
            Ok(limit) => limit,
            Err(e) => return Ok(failure(e)),
        };
        let source = match self.host.source().await {
            Ok(source) => source,
            Err(e) => return Ok(failure(e)),
        };
        let (built, note) = match self.host.built_roads().await {
            Ok(BuiltRoads::Ready(built)) => (Some(built), None),
            Ok(BuiltRoads::BeingMade(what)) => (None, Some(still_made(&what))),
            Ok(BuiltRoads::None) => (None, Some(SPANS_WITHOUT_BUILD.to_string())),
            Err(e) => return Ok(failure(e)),
        };
        let listed = blocking(move || {
            let mut more = false;
            let models: Vec<serde_json::Value> = capped(
                source
                    .objects
                    .models
                    .iter()
                    .filter(|model| in_rect(&source, model.at, rect))
                    .map(|model| objects::model_json(&source, model)),
                limit,
                &mut more,
            );
            let edits: Vec<serde_json::Value> = capped(
                source
                    .objects
                    .objects
                    .iter()
                    .filter(|edit| in_rect(&source, edit.generated_at, rect))
                    .map(|edit| objects::object_edit_json(&source, edit)),
                limit,
                &mut more,
            );
            let bridges: Vec<serde_json::Value> = capped(
                source
                    .objects
                    .bridges
                    .iter()
                    .filter(|bridge| in_rect(&source, bridge.at, rect))
                    .map(|bridge| objects::bridge_json(&source, bridge)),
                limit,
                &mut more,
            );
            let wanted: Vec<serde_json::Value> = capped(
                source.objects.wanted.iter().map(objects::wanted_json),
                limit,
                &mut more,
            );
            let spans: Vec<serde_json::Value> = match built.as_deref() {
                Some(generated) => capped(
                    generated
                        .spans
                        .iter()
                        .filter(|span| in_rect_metres(span.at, rect))
                        .map(objects::span_json),
                    limit,
                    &mut more,
                ),
                None => Vec::new(),
            };
            let mut value = json!({
                "models": models,
                "objects": edits,
                "bridges": bridges,
                "wanted": wanted,
                "spans": spans,
                "more": more,
            });
            if let (Some(note), Some(entry)) = (note, value.as_object_mut()) {
                entry.insert("note".to_string(), json!(note));
            }
            value
        })
        .await;
        Ok(match listed {
            Ok(value) => json_text(&value),
            Err(e) => failure(e),
        })
    }

    #[tool(
        description = "Places a model of the game's files, as catalog_search gives its path: `point` is [x, y] in map metres, `yaw_deg` the rotation in degrees clockwise from north (default 0), `pitch_deg` (nose up) and `roll_deg` (right side down) from -180 to 180 (default 0; only 0 for a house, road part, junction, bridge or panel), `scale` the uniform scale (0.1 to 10, default 1), `height` how high it stands above the ground in real metres (default: on the ground). Written to edits/objects.toml at once; there is no undo here. Returns the model as objects_list shows it."
    )]
    async fn model_place(
        &self,
        Parameters(params): Parameters<objects::PlaceParams>,
    ) -> Result<CallToolResult, McpError> {
        let tilt = (
            params.pitch_deg.unwrap_or(0.0),
            params.roll_deg.unwrap_or(0.0),
        );
        // the road catalogue says which models cannot be turned that way; it is read only when that matters
        let catalog = if needs_catalog(&params.model, tilt) {
            Some(self.host.catalog().await)
        } else {
            None
        };
        let result = self
            .host
            .edit_objects("Placed a model".to_string(), move |edits, source| {
                let what = "new model";
                check_tilt(what, catalog.as_ref(), &params.model, tilt)?;
                let id = edits.add_model(NewModel {
                    model: params.model,
                    at: geo_point(source, what, params.point)?,
                    yaw_deg: params.yaw_deg.unwrap_or(0.0),
                    pitch_deg: tilt.0,
                    roll_deg: tilt.1,
                    scale: params.scale.unwrap_or(1.0),
                    height: objects::height_of(params.height),
                    earthwork: None,
                    by: By::Ai,
                })?;
                let placed = edits
                    .models
                    .iter()
                    .find(|model| model.id == id)
                    .ok_or_else(|| invalid(what, "internal error: the model is missing"))?;
                Ok(objects::model_json(source, placed))
            })
            .await;
        Ok(entry_result(result))
    }

    #[tool(
        description = "Changes a placed model, by the id objects_list gives. What is left out stays as it is: `model` (as catalog_search gives its path), `point` ([x, y] in map metres), `yaw_deg`, `pitch_deg`, `roll_deg` (only 0 for a house, road part, junction, bridge or panel), `scale` and `height` (0 puts it on the ground). Returns the model as objects_list shows it."
    )]
    async fn model_change(
        &self,
        Parameters(params): Parameters<objects::ChangeParams>,
    ) -> Result<CallToolResult, McpError> {
        // only a new tilt or a new model can turn what is built upright, and only the entry says what the call
        // results in
        let turns =
            params.pitch_deg.is_some() || params.roll_deg.is_some() || params.model.is_some();
        let stored = if turns {
            // an error here is the error of the edit below
            self.host.source().await.ok().and_then(|source| {
                let found = source.objects.models.iter().find(|m| m.id == params.id);
                found.cloned()
            })
        } else {
            None
        };
        let asked = stored.is_some_and(|stored| {
            let model = params.model.as_deref().unwrap_or(&stored.model);
            let tilt = (
                params.pitch_deg.unwrap_or(stored.pitch_deg),
                params.roll_deg.unwrap_or(stored.roll_deg),
            );
            needs_catalog(model, tilt)
        });
        let catalog = if asked {
            Some(self.host.catalog().await)
        } else {
            None
        };
        let result = self
            .host
            .edit_objects(
                format!("Changed model {}", params.id),
                move |edits, source| {
                    let what = format!("model {}", params.id);
                    let model = edits
                        .models
                        .iter()
                        .find(|model| model.id == params.id)
                        .cloned()
                        .ok_or_else(|| invalid(&what, "unknown model"))?;
                    let mut changed = NewModel {
                        model: model.model,
                        at: model.at,
                        yaw_deg: model.yaw_deg,
                        pitch_deg: model.pitch_deg,
                        roll_deg: model.roll_deg,
                        scale: model.scale,
                        height: model.height,
                        earthwork: model.earthwork,
                        by: model.by,
                    };
                    if let Some(name) = params.model {
                        changed.model = name;
                    }
                    if let Some(point) = params.point {
                        changed.at = geo_point(source, &what, point)?;
                    }
                    if let Some(yaw_deg) = params.yaw_deg {
                        changed.yaw_deg = yaw_deg;
                    }
                    if let Some(pitch_deg) = params.pitch_deg {
                        changed.pitch_deg = pitch_deg;
                    }
                    if let Some(roll_deg) = params.roll_deg {
                        changed.roll_deg = roll_deg;
                    }
                    if let Some(scale) = params.scale {
                        changed.scale = scale;
                    }
                    if turns {
                        let tilt = (changed.pitch_deg, changed.roll_deg);
                        check_tilt(&what, catalog.as_ref(), &changed.model, tilt)?;
                    }
                    if let Some(height) = params.height {
                        changed.height = objects::height_of(Some(height));
                    }
                    edits.replace_model(params.id, changed)?;
                    let changed = edits
                        .models
                        .iter()
                        .find(|model| model.id == params.id)
                        .ok_or_else(|| invalid(&what, "internal error: the model is missing"))?;
                    Ok(objects::model_json(source, changed))
                },
            )
            .await;
        Ok(entry_result(result))
    }

    #[tool(
        description = "Edits an object of the last build, by the id the build gave it (`road/123:1-5/4`, as the editor shows it; a forest object is `forest/way/70/0` or `forest/beetle_trap:1:2/3`, a rock `rock/stone:3:4/0`): `action` is moved (needs `point`, [x, y] in map metres, and takes `yaw_deg`, default: as generated), deleted or replaced (needs `model`, as catalog_search gives its path), or `wanted` for a building of OpenStreetMap the plan dropped (needs nothing else; the building stands only once buildings are built). One entry per object: an edit of the same object again replaces it. The objects are the last build's, so build the roads first; a wish is taken without a build. Returns the entry as objects_list shows it."
    )]
    async fn object_edit(
        &self,
        Parameters(params): Parameters<objects::EditParams>,
    ) -> Result<CallToolResult, McpError> {
        let object: ObjectId = match params.object.parse() {
            Ok(object) => object,
            Err(e) => return Ok(failure(e.to_string())),
        };
        // a wish needs no build: no building is placed while the stage is off, and one the plan dropped is not in the
        // build either
        if params.action.eq_ignore_ascii_case("wanted") {
            let result = self
                .host
                .edit_objects(
                    format!("Wanted building {object}"),
                    move |edits, _source| {
                        let what = object.to_string();
                        let id = edits.set_wanted(object.clone(), By::Ai)?;
                        let entry = edits
                            .wanted
                            .iter()
                            .find(|wanted| wanted.id == id)
                            .ok_or_else(|| invalid(&what, "internal error: the wish is missing"))?;
                        Ok(objects::wanted_json(entry))
                    },
                )
                .await;
            return Ok(entry_result(result));
        }
        let built = match self.host.built_roads().await {
            Ok(BuiltRoads::Ready(generated)) => generated,
            Ok(BuiltRoads::BeingMade(what)) => return Ok(failure(still_made(&what))),
            Ok(BuiltRoads::None) => return Ok(failure(NO_OBJECTS)),
            Err(e) => return Ok(failure(e)),
        };
        let placed = built
            .objects
            .iter()
            .chain(&built.forestry.objects)
            .chain(&built.rocks.objects)
            .find(|placed| placed.id.as_ref() == Some(&object))
            .cloned();
        let Some(placed) = placed else {
            return Ok(failure(format!(
                "there is no object {object} in the last build"
            )));
        };
        let result = self
            .host
            .edit_objects(format!("Changed object {object}"), move |edits, source| {
                let what = object.to_string();
                // the build's object of an edited object is the edited one; its edit stays pinned to the original, as
                // in the editor
                let pin = edits
                    .objects
                    .iter()
                    .find(|entry| entry.object == object)
                    .map(|entry| {
                        (
                            entry.generated_model.clone(),
                            entry.generated_at,
                            entry.generated_yaw_deg,
                        )
                    });
                // the build's heading may be from before the edit (the server does not build again after one), or a
                // turn of its own (a moved pole goes on facing its lines): a move without a turn keeps the edit's
                let kept_yaw = edits.kept_yaw_deg(&object);
                let edit = match params.action.to_ascii_lowercase().as_str() {
                    "moved" => {
                        let point = params.point.ok_or_else(|| {
                            invalid(&what, "a move needs point, [x, y] in map metres")
                        })?;
                        ObjectAction::Moved {
                            at: geo_point(source, &what, point)?,
                            yaw_deg: params
                                .yaw_deg
                                .or(kept_yaw)
                                .unwrap_or_else(|| placed.yaw.to_degrees()),
                        }
                    }
                    "deleted" => ObjectAction::Deleted,
                    "replaced" => ObjectAction::Replaced {
                        model: params.model.clone().ok_or_else(|| {
                            invalid(
                                &what,
                                "a replacement needs model, a path of the game's files",
                            )
                        })?,
                    },
                    _ => {
                        return Err(invalid(
                            &what,
                            "the action is not moved, deleted or replaced",
                        ));
                    }
                };
                let (generated_model, generated_at, generated_yaw_deg) = match pin {
                    Some(pin) => pin,
                    None => (
                        placed.model,
                        source.frame.to_geo(placed.x, placed.y).map_err(|_| {
                            invalid(&what, "the object's place cannot be projected")
                        })?,
                        placed.yaw.to_degrees(),
                    ),
                };
                let id = edits.set_object_edit(NewObjectEdit {
                    object: object.clone(),
                    generated_model,
                    generated_at,
                    generated_yaw_deg,
                    edit,
                    by: By::Ai,
                })?;
                let entry = edits
                    .objects
                    .iter()
                    .find(|entry| entry.id == id)
                    .ok_or_else(|| invalid(&what, "internal error: the edit is missing"))?;
                Ok(objects::object_edit_json(source, entry))
            })
            .await;
        Ok(entry_result(result))
    }

    #[tool(
        description = "Replaces a bridge of the last build by a model, as a whole: `span` is the id objects_list gives the span (`\\\"123:1-5\\\"`), `model` the bridge model as catalog_search gives its path, `offset_m` how far above the deck it stands in real metres (default 0). The model is laid at its own size, never stretched to the span: a model longer than the span reaches into the ground at its ends. The spans are the last build's, so build the roads first. Returns the entry as objects_list shows it, with the span it took."
    )]
    async fn bridge_replace(
        &self,
        Parameters(params): Parameters<objects::BridgeParams>,
    ) -> Result<CallToolResult, McpError> {
        let built = match self.host.built_roads().await {
            Ok(BuiltRoads::Ready(generated)) => generated,
            Ok(BuiltRoads::BeingMade(what)) => return Ok(failure(still_made(&what))),
            Ok(BuiltRoads::None) => return Ok(failure(NO_SPANS)),
            Err(e) => return Ok(failure(e)),
        };
        let found = built
            .spans
            .iter()
            .find(|span| span.id == params.span)
            .cloned();
        let Some(span) = found else {
            return Ok(failure(format!(
                "there is no span {} in the last build; objects_list lists them",
                params.span
            )));
        };
        let result = self
            .host
            .edit_objects(
                format!("Replaced bridge {}", span.id),
                move |edits, source| {
                    let what = format!("span {}", span.id);
                    let at = source
                        .frame
                        .to_geo(span.at.0, span.at.1)
                        .map_err(|_| invalid(&what, "its place cannot be projected"))?;
                    let id = edits.set_bridge(NewBridge {
                        at,
                        ways: span
                            .ways
                            .iter()
                            .filter_map(|&raw| ElementId::from_raw(raw))
                            .collect(),
                        model: params.model,
                        yaw_deg: None,
                        offset_m: params.offset_m.unwrap_or(0.0),
                        earthwork: Earthwork::Fit,
                        by: By::Ai,
                    })?;
                    let entry = edits
                        .bridges
                        .iter()
                        .find(|bridge| bridge.id == id)
                        .ok_or_else(|| {
                            invalid(&what, "internal error: the replacement is missing")
                        })?;
                    let mut value = objects::bridge_json(source, entry);
                    if let Some(object) = value.as_object_mut() {
                        object.insert("span".to_string(), json!(span.id));
                    }
                    Ok(value)
                },
            )
            .await;
        Ok(entry_result(result))
    }

    #[tool(
        description = "Deletes a placed model, an object edit, a bridge replacement or a wish for a building, by the id objects_list gives, with the earthwork shapes attached to it in the same step. Written to edits/objects.toml and edits/terrain.toml at once; no undo here. Returns {\\\"deleted\\\": id}."
    )]
    async fn object_delete(
        &self,
        Parameters(params): Parameters<objects::IdParams>,
    ) -> Result<CallToolResult, McpError> {
        let id = params.id;
        Ok(
            match self
                .host
                .delete_object(format!("Deleted object {id}"), id)
                .await
            {
                Ok(()) => json_text(&json!({ "deleted": id })),
                Err(e) => failure(e),
            },
        )
    }

    #[tool(
        description = "Searches the models of the game, of the project's mods (`[[mods]]`) and Náves' own plants: each word of `query` must be in a model's class or file name, in-game name, folders, group or description, whatever the case; an empty query lists all by path. `limit` is at most 50 (the default). Returns {models, total, more, missing?}: each model's `path` (for model_place, model_change, object_edit and bridge_replace), `category` (the mod's name for a mod's model), `classes`, `name`, `description`, `mod` (null for the game and Náves' own plants), the `group` it is listed in, `length_m`, `width_m`, `height_m` (general models) and its `footprint` (null for a model whose size cannot be read): the corners in metres relative to the `point` it is placed at, the first value along the model's length (north at yaw 0), the second across it (east at yaw 0). `total` counts every match. `missing` says why some models are not searched (the models are still being read: ask again; a mod is not there). Needs the DayZ Server install for the road pieces and the DayZ game for the rest."
    )]
    async fn catalog_search(
        &self,
        Parameters(params): Parameters<objects::SearchParams>,
    ) -> Result<CallToolResult, McpError> {
        let limit = match params.limit {
            Some(0) => return Ok(failure("the limit must be at least 1")),
            Some(limit) => usize::try_from(limit).map_or(objects::SEARCH_LIMIT, |limit| {
                limit.min(objects::SEARCH_LIMIT)
            }),
            None => objects::SEARCH_LIMIT,
        };
        let road = self.host.catalog().await;
        let general = self.host.models().await;
        let mut missing = Vec::new();
        let general = match general {
            Ok(answer) => {
                missing = answer.missing;
                answer.read
            }
            Err(e) => {
                missing.push(e);
                None
            }
        };
        let road = match road {
            Ok(road) => Some(road),
            Err(e) if general.is_none() => {
                missing.insert(0, e);
                return Ok(failure(missing.join("; ")));
            }
            Err(e) => {
                missing.push(e);
                None
            }
        };
        let query = params.query;
        let found = blocking(move || {
            if let Some(read) = &general {
                missing.extend(
                    read.catalog
                        .unusable()
                        .iter()
                        .map(|m| format!("the mod {} gives no models: {}", m.name, m.why)),
                );
            }
            let (models, total) =
                objects::search(road.as_deref(), general.as_deref(), &query, limit);
            let mut value = json!({"models": models, "total": total, "more": total > models.len()});
            if let (false, Some(object)) = (missing.is_empty(), value.as_object_mut()) {
                object.insert("missing".to_string(), json!(missing.join("; ")));
            }
            value
        })
        .await;
        Ok(match found {
            Ok(value) => json_text(&value),
            Err(e) => failure(e),
        })
    }

    #[tool(
        description = "The numbers of the generated road network: kilometres per surface, pieces, stretches and how many are not closed, the median distance of the pieces from the OpenStreetMap line, the steepest grade, the deepest cut and highest fill, the length that vehicles cannot drive, the largest distance of a piece from the ground and the length of paths that are too steep to walk; and `warnings`: what the generation warns about, such as why the plants are left out. Generates the roads (the DayZ Server install is needed). A project without OpenStreetMap files has empty numbers."
    )]
    async fn roads_stats(&self) -> Result<CallToolResult, McpError> {
        let map = match self
            .host
            .map(MapNeeds {
                roads: true,
                ..MapNeeds::default()
            })
            .await
        {
            Ok(map) => map,
            Err(e) => return Ok(failure(e)),
        };
        let roads = map.roads.as_deref();
        let stats = roads.map(|r| r.stats.clone()).unwrap_or_default();
        Ok(match serde_json::to_value(&stats) {
            Ok(mut value) => {
                if let Some(answer) = value.as_object_mut() {
                    answer.insert("warnings".to_string(), json!(warnings_of(roads)));
                }
                json_text(&value)
            }
            Err(e) => failure(e.to_string()),
        })
    }

    #[tool(
        description = "What is wrong with the generated roads: a list of violations, each with its rule, a position in map metres and a message. Optional rule (road_not_drivable, road_misses_terrain, path_too_steep, road_grade, road_gap, road_kink, road_in_water, road_conflict, earthworks_capped, bank_too_steep, orphaned_edit, join_without_junction, junction_angle_overlaid, overlay_end_shows, overlay_end_above, tunnel_omitted, tunnel_made_underpass, bridge_levelled, bridge_culverted, ramp_dropped, junction_too_steep, road_far_from_ground, road_over_water, road_duplicate_dropped, bridge_clearance, bridge_blocks_road, bridge_not_built, bridge_buried, bridge_post_floats, bridge_end_step, road_roundabout_collapsed, road_loop_collapsed, road_sidepath_dropped, road_stub_dropped, road_island_collapsed, road_island_kept, road_bypass_dropped, road_bypass_kept, road_carriageways_merged, road_carriageways_kept, road_join_squared, road_join_not_squared, road_junctions_merged, road_junctions_not_merged, bridge_approach_made, bridge_end_at_junction, road_curve_widened, road_curve_too_tight, road_curve_planned, road_curve_not_planned, lot_smoothed, lot_surface_only, lot_excluded, lot_steep, lot_move_limited, road_in_lot_dropped, edit_broken, edit_original_changed, edit_outside_map) keeps only that rule. `warnings` lists what the generation warns about, such as why the plants are left out. Generates the roads. The findings that only a build makes (water_*, waterway_*, lake_*, river_*, rail_*, corridor_*, power_*, forest_object_*, vegetation_*, tree_*, osm_source*) are not listed here; `build` writes them to build/report.json."
    )]
    async fn validation_list(
        &self,
        Parameters(params): Parameters<ValidationParams>,
    ) -> Result<CallToolResult, McpError> {
        if let Some(rule) = &params.rule
            && !Rule::ALL
                .iter()
                .any(|r| !r.is_build_only() && r.id() == rule)
        {
            // the build-only rules are reported by `naves build`, never here
            let known: Vec<&str> = Rule::ALL
                .iter()
                .filter(|r| !r.is_build_only())
                .map(|r| r.id())
                .collect();
            return Ok(failure(format!(
                "unknown rule {rule:?}; the rules are: {}",
                known.join(", ")
            )));
        }
        let map = match self
            .host
            .map(MapNeeds {
                roads: true,
                ..MapNeeds::default()
            })
            .await
        {
            Ok(map) => map,
            Err(e) => return Ok(failure(e)),
        };
        let roads = map.roads.as_deref();
        let violations: Vec<serde_json::Value> = roads
            .map(|r| r.violations.as_slice())
            .unwrap_or_default()
            .iter()
            .filter(|v| {
                params
                    .rule
                    .as_deref()
                    .is_none_or(|rule| v.rule.id() == rule)
            })
            .map(|v| json!({ "rule": v.rule.id(), "x": v.at.0, "y": v.at.1, "message": v.message }))
            .collect();
        Ok(json_text(
            &json!({ "violations": violations, "warnings": warnings_of(roads) }),
        ))
    }

    #[tool(
        description = "Which imagery sources exist for the area of the project, best first: id, name, how much of the map it covers (0..1), pixel size in metres, licence, credit, whether it is non-commercial and a note. Whole-map sources that allow commercial use come first."
    )]
    async fn imagery_options(&self) -> Result<CallToolResult, McpError> {
        let project = match self.host.project().await {
            Ok(project) => project,
            Err(e) => return Ok(failure(e)),
        };
        let result = blocking(move || -> Result<serde_json::Value, String> {
            let window = MapGeo::new(&project)
                .and_then(|geo| geo.window(0.0))
                .map_err(|e| e.to_string())?;
            let sources = catalog(user_catalog_path().as_deref()).map_err(|e| e.to_string())?;
            let options: Vec<serde_json::Value> = options_for(&sources, window)
                .into_iter()
                .map(|o| {
                    json!({
                        "id": o.source.id,
                        "name": o.source.name,
                        "kind": match o.source.kind {
                            SourceKind::Stac { .. } => "stac",
                            SourceKind::Wms { .. } => "wms",
                        },
                        "covers": o.coverage_share,
                        "pixel_m": o.source.native_m,
                        "licence": o.source.licence,
                        "attribution": o.source.attribution,
                        "non_commercial": o.source.non_commercial,
                        "note": o.source.note,
                    })
                })
                .collect();
            Ok(json!({
                "area": {
                    "west": window.west,
                    "south": window.south,
                    "east": window.east,
                    "north": window.north,
                },
                "options": options,
            }))
        })
        .await;
        Ok(match result.and_then(|r| r) {
            Ok(value) => json_text(&value),
            Err(e) => failure(e),
        })
    }

    #[tool(
        description = "Fetch imagery from a catalogue source (an id from imagery_options) for the area of the project: the files go into the imagery folder and are listed in naves.toml with their licence. Takes only catalogue ids, no addresses. Can take minutes and download hundreds of megabytes. Returns the files and warnings."
    )]
    async fn imagery_fetch(
        &self,
        Parameters(params): Parameters<FetchParams>,
    ) -> Result<CallToolResult, McpError> {
        let result = self
            .host
            .fetch_imagery(
                params.id,
                FetchRequest {
                    from: params.from,
                    to: params.to,
                },
            )
            .await;
        Ok(match result {
            Ok((files, warnings)) => json_text(&json!({
                "files": files.iter().map(|f| json!({
                    "path": f.path,
                    "attribution": f.attribution,
                    "licence": f.licence,
                    "non_commercial": f.non_commercial,
                })).collect::<Vec<_>>(),
                "warnings": warnings,
            })),
            Err(e) => failure(e),
        })
    }

    #[tool(
        description = "Imports the OpenStreetMap extracts listed in sources.osm into the project's own copy (osm/copy.osm.pbf) for the area of the map and a margin of 1 km. Builds read only this copy. Without refresh only what the copy lacks is added (nothing when it covers the map); with refresh true the copy is replaced by a new read of the extracts, and changed_edits lists the road edits whose OpenStreetMap original changed. Returns {outcome: created|extended|up_to_date|refreshed, nodes, ways, relations, changed_edits (\"w<id>\" for ways, \"n<id>\" for moved nodes), warnings}. Can take a minute for large extracts."
    )]
    async fn osm_import(
        &self,
        Parameters(params): Parameters<osm::ImportParams>,
    ) -> Result<CallToolResult, McpError> {
        Ok(match self.host.osm_import(params.refresh).await {
            Ok(report) => json_text(&osm::outcome_json(&report)),
            Err(e) => failure(e),
        })
    }

    #[tool(
        description = "The kinds of feature in the project's OpenStreetMap copy that touch the map, with how many of each: {kind_id: count}. Kinds: road, path, lot, railway, rail_point, platform, waterway, water_point, water_area, ground, piste, woodland, tree_line, tree, building, settlement, place, barrier, power, aerialway, point_object. Needs osm_import first."
    )]
    async fn osm_kinds(&self) -> Result<CallToolResult, McpError> {
        let project = match self.host.project().await {
            Ok(project) => project,
            Err(e) => return Ok(failure(e)),
        };
        let data = match self.host.osm_data().await {
            Ok(data) => data,
            Err(e) => return Ok(failure(e)),
        };
        let counted = blocking(move || -> Result<serde_json::Value, String> {
            let frame = MapGeo::new(&project).map_err(|e| e.to_string())?;
            let counts =
                naves_export::osm_report::count_kinds(&data, &frame).map_err(|e| e.to_string())?;
            Ok(osm::kinds_json(&counts))
        })
        .await;
        Ok(match counted.and_then(|r| r) {
            Ok(value) => json_text(&value),
            Err(e) => failure(e),
        })
    }

    #[tool(
        description = "The features of one kind (an id from osm_kinds) of the project's OpenStreetMap copy that touch a rectangle of the map in map metres: id (n<id>, w<id> or r<id>), tags and points ([x, y], rounded to 0.01 m; relations have none). 200 per page; page counts from 0 and `more` says whether another page follows. Needs osm_import first."
    )]
    async fn osm_features(
        &self,
        Parameters(params): Parameters<osm::FeaturesParams>,
    ) -> Result<CallToolResult, McpError> {
        let Some(kind) = naves_core::osmkind::Kind::from_id(&params.kind) else {
            return Ok(failure(osm::unknown_kind(&params.kind)));
        };
        let rect = (params.x0, params.y0, params.x1, params.y1);
        let finite = [params.x0, params.y0, params.x1, params.y1]
            .iter()
            .all(|v| v.is_finite());
        if !finite || params.x1 <= params.x0 || params.y1 <= params.y0 {
            return Ok(failure(
                "the bounds must be finite with x0 < x1 and y0 < y1",
            ));
        }
        let project = match self.host.project().await {
            Ok(project) => project,
            Err(e) => return Ok(failure(e)),
        };
        let size = project.map_size_m();
        if params.x1 < 0.0 || params.y1 < 0.0 || params.x0 > size || params.y0 > size {
            return Ok(failure(format!(
                "the rectangle is outside the map (0..{size} m)"
            )));
        }
        let data = match self.host.osm_data().await {
            Ok(data) => data,
            Err(e) => return Ok(failure(e)),
        };
        let page = params.page.unwrap_or(0);
        let listed = blocking(move || -> Result<serde_json::Value, String> {
            let frame = MapGeo::new(&project).map_err(|e| e.to_string())?;
            Ok(osm::features_json(&data, &frame, kind, rect, page))
        })
        .await;
        Ok(match listed.and_then(|r| r) {
            Ok(value) => json_text(&value),
            Err(e) => failure(e),
        })
    }

    #[tool(
        description = "What the editor shows: rect {x0, y0, x1, y1} in map metres, level, base_map, layers (ids), tool, selection (null or {level, title, at, way, node}) and pointer (null or [x, y]). Only in the editor."
    )]
    async fn view_get(&self) -> Result<CallToolResult, McpError> {
        Ok(view_result(self.host.view_get().await))
    }

    #[tool(
        description = "Move the editor's view: give a rectangle (x0, y0, x1, y1, map metres; it is fitted into the view so all of it shows) or a point (x, y; centres on it and keeps the zoom). Returns what view_get returns, after the move. Only in the editor."
    )]
    async fn view_go(
        &self,
        Parameters(params): Parameters<ViewGoParams>,
    ) -> Result<CallToolResult, McpError> {
        Ok(match params.target() {
            Ok(target) => view_result(self.host.view_go(target).await),
            Err(e) => failure(e),
        })
    }

    #[tool(
        description = "Build the mod and the server mission of the project (takes a while). Returns the mod and mission folders, warnings and the progress lines. Needs DayZ Tools and Proton, see the manual."
    )]
    async fn build(&self) -> Result<CallToolResult, McpError> {
        Ok(match self.host.build().await {
            Ok((out, progress)) => json_text(&build_json(&out, &progress)),
            Err(e) => failure(e),
        })
    }
}

/// The answer of `view_get` and `view_go`.
fn view_result(result: Result<ViewState, String>) -> CallToolResult {
    match result {
        Ok(state) => match serde_json::to_value(&state) {
            Ok(value) => json_text(&value),
            Err(e) => failure(e.to_string()),
        },
        Err(e) => failure(e),
    }
}

/// What the `build` tool returns: the folders, the warnings and the progress lines, and the one-line summaries of
/// the stages. `lots` is left out when the lot stage did not run (its switch is `LOTS_ENABLED`).
fn build_json(out: &BuildOutput, progress: &[String]) -> serde_json::Value {
    let mut value = json!({
        "mod_dir": out.mod_dir,
        "mission_dir": out.mission_dir,
        "warnings": out.warnings,
        "bridges": out.bridges,
        "planning": out.planning,
        "smoothing": out.smoothing,
        "progress": progress,
    });
    if let (Some(lots), Some(object)) = (&out.lots, value.as_object_mut()) {
        object.insert("lots".to_string(), serde_json::Value::from(lots.clone()));
    }
    if let (Some(edits), Some(object)) = (&out.edits, value.as_object_mut()) {
        object.insert("edits".to_string(), serde_json::Value::from(edits.clone()));
    }
    if let (Some(weather), Some(object)) = (&out.weather, value.as_object_mut()) {
        object.insert(
            "weather".to_string(),
            serde_json::Value::from(weather.clone()),
        );
    }
    if let (false, Some(object)) = (out.mods.is_empty(), value.as_object_mut()) {
        object.insert(
            "mods".to_string(),
            serde_json::Value::from(out.mods.clone()),
        );
    }
    value
}

#[expect(
    clippy::unused_async_trait_impl,
    reason = "the impl is generated by rmcp's tool_handler macro, not by us"
)]
#[tool_handler(router = self.tool_router)]
impl ServerHandler for NavesMcp {
    fn get_info(&self) -> rmcp::model::ServerConfig {
        rmcp::model::ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::from_build_env())
            .with_instructions(self.host.instructions().to_string())
    }

    /// As the macro would write it, but a call that its client cancels, or whose client is gone, ends here: what it waited
    /// for is dropped, and the generation or build it started stops with it.
    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, McpError> {
        let given_up = context.ct.clone();
        let to_the_end = TO_THE_END.contains(&request.name.as_ref());
        let call = ToolCallContext::new(self, request, context);
        if to_the_end {
            return self.tool_router.call(call).await;
        }
        tokio::select! {
            answer = self.tool_router.call(call) => answer,
            // nobody reads this answer
            () = given_up.cancelled() => Ok(failure("the call was cancelled").into()),
        }
    }
}

/// Serves the project in `dir` over standard input and output until the client disconnects.
///
/// # Errors
///
/// The transport fails or the server stops with an error.
pub async fn serve(dir: &Path) -> anyhow::Result<()> {
    let locate: ToolLocator =
        Arc::new(|| crate::user_prefs::locate_tools().map_err(|e| e.to_string()));
    let models: ModelLocator =
        Arc::new(|| crate::user_prefs::locate_models().map_err(|e| e.to_string()));
    let host = StandaloneHost::new(dir, locate).with_model_places(models);
    let service = NavesMcp::new(Host::Standalone(Box::new(host)))
        .serve(rmcp::transport::stdio())
        .await
        .map_err(|e| anyhow::anyhow!("cannot start the MCP server: {e}"))?;
    service.waiting().await?;
    Ok(())
}

const NOT_REACHABLE: &str = "cannot reach the Náves editor: it is not running, or Settings → Agent → Let agents use the editor is off";

/// The byte bridge of `naves mcp --attach <endpoint>`: connects to the MCP server of a running editor with the
/// token from `NAVES_MCP_TOKEN` and copies standard input and output to it until either side ends. Neither the
/// token nor the endpoint name is put into an error.
///
/// # Errors
///
/// The token is missing or malformed, the editor cannot be reached, or copying fails.
pub async fn attach(name: &str) -> anyhow::Result<()> {
    use naves_core::mcp_token::{TOKEN_ENV, Token};

    let token = std::env::var(TOKEN_ENV)
        .ok()
        .and_then(|v| Token::from_hex(v.trim()).ok())
        .ok_or_else(|| anyhow::anyhow!("{TOKEN_ENV} is not set or is not a Náves token"))?;
    let stream = endpoint::connect(name, &token)
        .await
        .map_err(|_| anyhow::anyhow!(NOT_REACHABLE))?;
    bridge(stream).await
}

/// The byte bridge of the bare `naves mcp --attach`: finds the running editor through its discovery file (see
/// [`naves_core::editor_discovery::candidates`] for the order; with `project` only the editor that has this
/// folder open) and connects to the first that answers. Stale and damaged files are skipped.
///
/// # Errors
///
/// No editor answers, or copying fails.
pub async fn attach_found(project: Option<&Path>) -> anyhow::Result<()> {
    use naves_core::editor_discovery::{candidates, folder};
    use naves_core::mcp_token::Token;

    let canonical = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    let files = folder()
        .map(|f| discovery::read_folder(&f))
        .unwrap_or_default()
        .into_iter()
        .map(|mut f| {
            f.project = canonical(&f.project);
            f
        })
        .collect();
    let cwd = std::env::current_dir().map_or_else(|_| PathBuf::new(), |d| canonical(&d));
    let project = project.map(canonical);
    for file in candidates(files, &cwd, project.as_deref()) {
        let Ok(token) = Token::from_hex(&file.token) else {
            continue;
        };
        match endpoint::connect(&file.endpoint, &token).await {
            Ok(stream) => return bridge(stream).await,
            // a stale file: the editor is gone
            Err(e) => tracing::debug!("an editor did not answer: {}", e.kind()),
        }
    }
    Err(anyhow::anyhow!(NOT_REACHABLE))
}

/// Copies standard input and output to the editor until either side ends.
async fn bridge(stream: endpoint::Stream) -> anyhow::Result<()> {
    use tokio::io::{AsyncWriteExt as _, copy};

    let (mut from_editor, mut to_editor) = tokio::io::split(stream);
    let mut stdin = tokio::io::stdin();
    let mut stdout = tokio::io::stdout();

    let up = async {
        copy(&mut stdin, &mut to_editor).await?;
        // The client left: let the editor see it.
        to_editor.shutdown().await
    };
    let down = async {
        copy(&mut from_editor, &mut stdout).await?;
        stdout.flush().await
    };
    tokio::pin!(up, down);
    tokio::select! {
        r = &mut down => r?,
        r = &mut up => {
            r?;
            // Answers still on their way are delivered until the editor closes.
            down.await?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn output(lots: Option<&str>) -> BuildOutput {
        BuildOutput {
            mod_dir: PathBuf::from("/mod"),
            mission_dir: PathBuf::from("/mission"),
            warnings: vec!["a warning".to_string()],
            mods: Vec::new(),
            bridges: vec!["a bridge".to_string()],
            planning: None,
            smoothing: None,
            lots: lots.map(str::to_string),
            edits: None,
            weather: None,
        }
    }

    #[test]
    fn the_build_result_has_no_lot_key_when_the_stage_did_not_run() {
        let value = build_json(&output(None), &["a progress line".to_string()]);
        assert!(value.get("lots").is_none(), "{value}");
        // exactly the keys a build had before the lot stage existed
        // sorted: the order of the keys of a JSON object is not part of the MCP contract (clients read
        // objects by key), and it depends on serde_json's `preserve_order`, which the ACP SDK turns on
        let mut keys: Vec<&String> = value
            .as_object()
            .expect("an object")
            .keys()
            .collect::<Vec<_>>();
        keys.sort();
        assert_eq!(
            keys,
            [
                "bridges",
                "mission_dir",
                "mod_dir",
                "planning",
                "progress",
                "smoothing",
                "warnings"
            ]
        );
    }

    #[test]
    fn the_build_result_has_the_edits_line_when_there_was_something_to_say() {
        let mut out = output(None);
        out.edits =
            Some("Edits: 1 applied, 0 broken, 0 changed since the edit, 0 outside the map".into());
        let value = build_json(&out, &[]);
        assert!(
            value["edits"]
                .as_str()
                .unwrap()
                .starts_with("Edits: 1 applied")
        );
    }

    #[test]
    fn the_build_result_has_the_lot_line_when_the_stage_ran() {
        let value = build_json(&output(Some("Lots: none")), &[]);
        assert_eq!(value["lots"], "Lots: none");
    }
}
