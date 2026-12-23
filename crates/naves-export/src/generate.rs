// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Generation: everything the build decides before a file is written.
//!
//! DEM, base heightmap, the OSM ways, features, the road graph, the catalog of the game's road pieces,
//! the placement, height profiles, the terrain shaped to fit them, the objects and the user's edits, the
//! ground on the shaped terrain, the paths and the road bed painted on it, the checks and the violations.
//! Nothing here touches the project folder or runs a tool other than dayzmake-core for the catalog, so the editor
//! can run it too.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use naves_core::bridgefit::mark_placed;
use naves_core::bridgeground::{BridgeSpan, bridge_spans};
use naves_core::bridgekind::{
    BridgeFit, BridgeLine, BridgeWater, choose, crossing_thickness, fit_bridges_with_water,
};
use naves_core::catalog::{BridgeModel, PieceCatalog};
use naves_core::checks::{DriveState, PieceCheck, check_roads_on_terrain, check_walkable};
use naves_core::conform::{
    AreaPatch, Conformed, LevelPatch, buried_in_decks, conform_held, floating_posts,
};
use naves_core::culvert::pipe_objects;
use naves_core::dem::Dem;
use naves_core::dips::{Dip, DipAction, decide, find_dips};
use naves_core::edits::objects::{BridgeReplacement, Earthwork, PlacedModel};
use naves_core::edits::{
    Attached, By, EditReport, ElementId, GroundEdits, GroundReport, Height, HeightMode,
    ObjectEdits, Shape, ShapeKind, Stage, TerrainEdits, TerrainReport, WayAction, WayEdits,
    apply_ground_edits, apply_lot_edits, apply_terrain_edits, apply_way_edits,
};
use naves_core::features::{
    Feature, FeatureKind, WaterLine, bridge_water_lines, road_features, water_lines,
};
use naves_core::gridsolve::{GridCrossing, GridInput, solve_grid, violations as grid_violations};
use naves_core::heightmap::{Heightmap, HeightmapError, MapGeo, build_heightmap};
use naves_core::junctions::{
    Junction, JunctionKind, Junctions, add_lot_entries, find_junctions, hold_levelled_crossings,
};
use naves_core::lot::{
    Assessed, LOT_INSIDE_TOL_M, LOTS_ENABLED, LotArea, LotReport, LotSurface, SurfaceSource,
    contains, edge_distance,
};
use naves_core::netclean::{self, CleanReport, CutAccess, surviving_entries};
use naves_core::objects::{
    GeneratedObject, ObjectId, Override, Overrides, PinnedEdit, PlacedObject, apply_overrides,
    bridge_object_height, panel_object_height, road_object_id, road_objects,
};
use naves_core::osm::{LandPolygon, OsmLand, OsmWays, ways_from};
use naves_core::osmcopy::{project_copy, project_data};
use naves_core::osmkind::{PlaceName, place_names};
use naves_core::power::clearance::DeckSurface;
use naves_core::power::models::pole_model;
use naves_core::power::poles::{Pole, PoleGround};
use naves_core::power::wires::WirePiece;
use naves_core::power::{self, POWER_ENABLED, POWER_PRESET, PowerInput, PowerReport};
use naves_core::profile::{Profiles, RoadStrip, solve_clearing};
use naves_core::project::{HeightSolve, Project, Scale, TreeCoverFile};
use naves_core::reroute::{REROUTE_ENABLED, RerouteParams, RerouteReport, reroute_graph};
use naves_core::roadnet::{
    BridgeOverRoad, DroppedDuplicate, Levelled, RampDropped, RoadGraph, build_graph,
    collapse_small_rings, crossings_under, drop_duplicates, drop_levelled_ramps,
    level_low_crossings, open_underpasses, over_crossings, stretch_ways, with_bridge_spans,
};
use naves_core::roadplace::{
    PlacedKind, PlacedNetwork, PlacedRoad, Underpass, longest_bridge, place_network,
};
use naves_core::sideslope::side_slopes;
use naves_core::smooth::{
    SMOOTH_ENABLED, SmoothParams, SmoothReport, WaterTest, min_radius, smooth_graph_in_water,
};
use naves_core::surface::{LoadedSources, SurfaceClass, SurfaceGrid, build_surfaces};
use naves_core::surround::{
    area_surroundings, osm_surroundings, power_surroundings, road_surroundings,
};
use naves_core::treecover::TreeCover;
use naves_core::validate::{
    Violation, check_roads, edit_violations, lot_violations, object_violations, sort_violations,
    water_test,
};
use naves_core::vegetation::region::map_warnings;
use naves_core::vegetation::{VEGETATION_ENABLED, VegetationReport};
use naves_formats::osm::OsmData;
use serde::Serialize;

use crate::build::BuildError;
use crate::catalog_read::{check_power_models, road_catalog};
use crate::osm_report::{OsmSummary, summarize};
use crate::tools::Tools;
use crate::vegetation_stage::{
    GroundInput, Tilt, VegetationParams, ground_for_vegetation, vegetation,
};

/// Share of the map that the land cover may leave undecided before the build says so.
const UNCOVERED_WARN_SHARE: f64 = 0.01;
/// Extra width of the ground painted under a road, so that grass does not grow through it.
const ROAD_BED_MARGIN_M: f64 = 2.0;
/// Margin around the map in which OSM ways are read, in metres.
pub(crate) const WAY_MARGIN_M: f64 = naves_core::osmcopy::READ_MARGIN_M;

/// What the road network came to.
#[derive(Debug, Clone, PartialEq, Default, Serialize)]
pub struct RoadStats {
    /// Kilometres of road per family, in map metres.
    pub km_by_family: BTreeMap<String, f64>,
    /// How many stretches the roads were cut into.
    pub stretches: usize,
    /// Stretches that meet what they have to meet.
    pub closed: usize,
    /// Stretches that miss by a tolerable amount; not told apart from `closed` (the placement reports only
    /// the stretches it could not close).
    pub tolerated: usize,
    /// Stretches that miss by more than the tolerance.
    pub open: usize,
    /// Median distance of the placed pieces from the OSM line.
    pub median_deviation_m: f64,
    /// The steepest grade of any piece.
    pub max_grade: f64,
    /// The deepest cut into the terrain.
    pub max_cut_m: f32,
    /// The highest fill.
    pub max_fill_m: f32,
    /// How many road objects were placed.
    pub pieces: usize,
    /// Length of road that vehicles cannot drive, in map metres.
    pub not_drivable_m: f64,
    /// The largest distance of any piece above or below the terrain.
    pub largest_miss_m: f64,
    /// Length of paths that are too steep to walk, in map metres.
    pub paths_too_steep_m: f64,
}

/// A bridge the placement built: one run of bridge objects, an OpenStreetMap bridge or one over a dip alike. It is
/// what a bridge replacement of `edits/objects.toml` takes as a whole, and what the editor lists.
#[derive(Debug, Clone, PartialEq)]
pub struct BuiltSpan {
    /// The id of the stretch the run belongs to: `123:1-5`, or a part cut from it, `123:1-5/bridge0`.
    pub id: String,
    /// The OpenStreetMap ways that stretch was made from (see [`naves_core::roadnet::stretch_ways`]).
    pub ways: Vec<i64>,
    /// The middle between the ports, in map metres.
    pub at: (f64, f64),
    /// The heading of the deck, in radians clockwise from north.
    pub heading: f64,
    /// The distance between the ports, in map metres.
    pub length: f64,
    /// The deck level at [`BuiltSpan::at`], in map metres.
    pub deck: f64,
    /// The width of the deck, in map metres: the widest object of the run.
    pub width: f64,
    /// Where the road enters and where it leaves, in map metres.
    pub ports: [(f64, f64); 2],
    /// The deck level at each of [`BuiltSpan::ports`], in map metres.
    pub port_decks: [f64; 2],
    /// The generated objects of the run: the ones a replacement removes.
    pub objects: Vec<ObjectId>,
    /// What the span looks like: the model's name without its folder and extension (`bridge_wood2`), or
    /// `Concrete panels` for a panel grid, which is not one model.
    pub kind: String,
}

/// What the models and bridge replacements of `edits/objects.toml` came to.
#[derive(Debug, Clone, PartialEq, Default, Serialize)]
pub struct ObjectsReport {
    /// The placed models that are in the world file.
    pub placed: usize,
    /// The bridges a model replaced.
    pub replaced_bridges: usize,
    /// The `[[object]]` entries of `edits/objects.toml` that the build applied to a generated object: moved, deleted or
    /// replaced. An entry that found no object is not counted, and neither is an edit of the old
    /// `edits/overrides.toml`.
    pub edited: usize,
    /// The ids of the entries that lie outside the map: kept in the file, not built.
    pub outside: Vec<u64>,
    /// The ids of the bridge replacements that found no bridge within [`BRIDGE_MATCH_M`]: the bridge is built as
    /// generated and the entry is kept as it is.
    pub broken: Vec<u64>,
}

/// Everything the build needs, and the editor shows.
#[derive(Debug, Clone)]
pub struct Generated {
    /// The DEM as sampled, before any edit: what `offset` heights of terrain edits are relative to.
    pub dem: Heightmap,
    /// The terrain the roads are fitted on: the DEM with the `ground` terrain edits.
    pub base: Heightmap,
    /// The terrain shaped to fit the roads (the base if there are none).
    pub heightmap: Heightmap,
    /// The ground on the shaped terrain, with the road beds and paths painted on it.
    pub surfaces: SurfaceGrid,
    /// The objects of the world, with the user's edits applied, in the order of their ids.
    pub objects: Vec<PlacedObject>,
    /// The height at which each object stands, in the order of `objects`.
    pub heights: Vec<f32>,
    /// The outline of every object on the map in map metres, in the order of `objects`, then the deck of every
    /// span in the order of `spans`: what the map's Objects layer draws.
    pub footprints: Vec<Vec<(f64, f64)>>,
    /// The roads and paths in map coordinates.
    pub features: Vec<Feature>,
    /// The measurements of every road piece.
    pub pieces: Vec<PieceCheck>,
    /// Everything that is wrong, sorted by rule.
    pub violations: Vec<Violation>,
    /// The numbers.
    pub stats: RoadStats,
    /// Things worth knowing about the ground and the roads that are not violations.
    pub warnings: Vec<String>,
    /// The land cover was used.
    pub used_land_cover: bool,
    /// OpenStreetMap was used.
    pub used_osm: bool,
    /// The tree cover files the vegetation stage read, for the credits: all the listed ones, whether a place used
    /// them or not. Empty when the stage is off.
    pub used_tree_cover: Vec<TreeCoverFile>,
    /// The named places of the project's OSM copy on the map, for the world config's `class Names`.
    pub place_names: Vec<PlaceName>,
    /// What the project's OSM copy holds of the map, and when it was imported; `None` without OpenStreetMap.
    pub osm: Option<OsmSummary>,
    /// What every OpenStreetMap bridge was built from, and why, in the order of their stretches.
    pub bridges: Vec<BridgeFit>,
    /// Every bridge the build laid, in the order of the network: the OpenStreetMap bridges and the ones over a dip.
    pub spans: Vec<BuiltSpan>,
    /// What the models and bridge replacements of `edits/objects.toml` did.
    pub objects_report: ObjectsReport,
    /// What the hand-made edits of `edits/ways.toml` did.
    pub edits: EditReport,
    /// What the terrain edits of `edits/terrain.toml` did, both stages.
    pub terrain: TerrainReport,
    /// What the ground edits of `edits/ground.toml` did.
    pub ground: GroundReport,
    /// The edited ways that lie outside the map, with the `(lat, lon)` of their first node.
    pub edits_outside: Vec<(ElementId, (f64, f64))>,
    /// What the smoothing of the road graph did; `None` when the stage is off or there are no roads.
    pub smooth: Option<SmoothReport>,
    /// What road planning did to the road graph; `None` when the stage is off or there are no roads.
    pub reroute: Option<RerouteReport>,
    /// What the lot stage found and decided; `None` when the stage is off.
    pub lots: Option<LotReport>,
    /// What the clean-up of the road graph did (empty when there are no roads).
    pub clean: CleanReport,
    /// The trees, bushes and hedge plants of the vegetation stage: not part of `objects`, written to the world after
    /// every other object. Empty when the stage is off.
    pub vegetation: Vec<PlacedObject>,
    /// The height at which each of `vegetation` stands, in the same order.
    pub vegetation_heights: Vec<f32>,
    /// How far each of `vegetation` leans (bushes only), in the same order.
    pub vegetation_tilts: Vec<Tilt>,
    /// What the vegetation stage did; `None` when the stage is off.
    pub vegetation_report: Option<VegetationReport>,
    /// The wire pieces of the power lines, written to the world after the trees. Empty when the stage is off.
    pub wires: Vec<WirePiece>,
    /// What the power line stage did; `None` when the stage is off.
    pub power_report: Option<PowerReport>,
}

/// The roads of a project: nothing when it has none.
struct Roads {
    net: PlacedNetwork,
    graph: RoadGraph,
    profiles: Profiles,
    junctions: Junctions,
    conformed: Option<Conformed>,
    catalog: Option<PieceCatalog>,
    /// The dips of the final placement and what is done about each.
    dips: Vec<(Dip, DipAction)>,
    /// What the grid height solve could not keep; empty for the per-joint solve, which reports through
    /// [`Conformed`] instead.
    grid_findings: Vec<Violation>,
}

/// The roads and streams read from OpenStreetMap, with the hand-made edits applied.
struct Read {
    features: Vec<Feature>,
    /// Streams, rivers and canals in map metres: what road planning crosses only as often as the drawn line does.
    water: Vec<Vec<(f64, f64)>>,
    /// The water under bridges and dips: the lines of `water` and the ditches and drains, each with its kind and
    /// width (see [`bridge_water_lines`]). A dip over one of these is reported rather than filled; road planning
    /// keeps `water`, because a ditch is a shallow cut that a road crosses anywhere.
    bridge_water: Vec<WaterLine>,
    /// What the edits of `edits/ways.toml` did.
    edits: EditReport,
    /// The added or modified ways none of whose nodes lies on the map, with the `(lat, lon)` of their first node.
    outside: Vec<(ElementId, (f64, f64))>,
    /// The ways of the extract as read, before the edits: the lot edits resolve their nodes from them.
    extract: OsmWays,
    /// The edits, for the lot stage.
    way_edits: WayEdits,
    /// The terrain edits.
    terrain: TerrainEdits,
    /// The ground edits: the classes and soft edges the user painted on the decided ground.
    ground: GroundEdits,
    /// The placed models, the edits of generated objects and the bridge replacements of `edits/objects.toml`.
    objects: ObjectEdits,
    /// The raw ids of the ways with the edits applied: what a shape attached to a way is checked against.
    way_ids: BTreeSet<i64>,
}

/// The source layer of a project: the OpenStreetMap ways as read, the hand-made edits of `edits/ways.toml` and
/// the ways with the edits applied. The build and the editor read it through [`read_source`], so both see the
/// same roads.
#[derive(Debug, Clone)]
pub struct Source {
    /// The conversion between map metres and latitude and longitude of the project.
    pub frame: MapGeo,
    /// The side of the map in metres.
    pub map_size_m: f64,
    /// The ways of the OpenStreetMap extract as read, before any edit.
    pub extract: OsmWays,
    /// The hand-made edits of `edits/ways.toml`.
    pub edits: WayEdits,
    /// The ways with `edits` applied to `extract`.
    pub ways: OsmWays,
    /// What applying the edits did.
    pub report: EditReport,
    /// The terrain strokes and earthwork shapes of `edits/terrain.toml`.
    pub terrain: TerrainEdits,
    /// The ground classes and soft edges of `edits/ground.toml`.
    pub ground: GroundEdits,
    /// The placed models, the edits of generated objects and the bridge replacements of `edits/objects.toml`.
    pub objects: ObjectEdits,
}

impl Source {
    /// Recomputes `ways` and `report` from `extract` and `edits`, after `edits` has changed.
    pub fn reapply(&mut self) {
        let (ways, report) = apply_way_edits(&self.extract, &self.edits);
        self.ways = ways;
        self.report = report;
    }
}

/// Reads the source layer of `project_dir`: the OpenStreetMap data of the project (its copy), the edits of
/// `edits/ways.toml` and the ways with the edits applied.
///
/// # Errors
///
/// [`BuildError`] when the projection cannot be made, the project's OSM copy is missing, does not cover the map or cannot
/// be read ([`BuildError::OsmCopy`], whose message names `naves osm import`), or the edits file is damaged.
pub fn read_source(project_dir: &Path, project: &Project) -> Result<Source, BuildError> {
    let data = project_data(project_dir, project)?;
    read_source_with(project_dir, project, data.as_deref())
}

/// As [`read_source`], with the project's OSM data already loaded (`None` for a project without OSM extracts).
pub(crate) fn read_source_with(
    project_dir: &Path,
    project: &Project,
    data: Option<&OsmData>,
) -> Result<Source, BuildError> {
    let frame = MapGeo::new(project).map_err(HeightmapError::from)?;
    let extract = match data {
        Some(data) => {
            let window = frame.window(WAY_MARGIN_M).map_err(HeightmapError::from)?;
            ways_from(data, window)
        }
        None => OsmWays::default(),
    };
    let edits = WayEdits::load(project_dir).map_err(|source| BuildError::Edits {
        path: project_dir.join("edits/ways.toml"),
        source,
    })?;
    let (ways, report) = apply_way_edits(&extract, &edits);
    let terrain = TerrainEdits::load(project_dir).map_err(|source| BuildError::Edits {
        path: project_dir.join("edits/terrain.toml"),
        source,
    })?;
    let ground = GroundEdits::load(project_dir).map_err(|source| BuildError::Edits {
        path: project_dir.join("edits/ground.toml"),
        source,
    })?;
    let objects = ObjectEdits::load(project_dir).map_err(|source| BuildError::Edits {
        path: project_dir.join("edits/objects.toml"),
        source,
    })?;
    Ok(Source {
        frame,
        map_size_m: project.map_size_m(),
        extract,
        edits,
        ways,
        report,
        terrain,
        ground,
        objects,
    })
}

fn read_features(
    project: &Project,
    project_dir: &Path,
    frame: &MapGeo,
    source: Option<Source>,
    data: Option<&OsmData>,
    progress: &dyn Fn(&str),
) -> Result<Read, BuildError> {
    let source = if let Some(source) = source {
        source
    } else {
        if data.is_some() {
            progress("Reading the roads");
        }
        read_source_with(project_dir, project, data)?
    };
    let map_size = project.map_size_m();
    Ok(Read {
        features: road_features(&source.ways, frame, map_size),
        water: water_lines(&source.ways, frame, map_size),
        bridge_water: bridge_water_lines(&source.ways, frame, map_size),
        outside: ways_outside(&source.ways, &source.edits, frame, map_size),
        edits: source.report,
        extract: source.extract,
        way_edits: source.edits,
        terrain: source.terrain,
        ground: source.ground,
        objects: source.objects,
        way_ids: source.ways.ways.iter().map(|w| w.id).collect(),
    })
}

/// The ways that `edits` add or modify, as they are in `ways`, none of whose nodes lies on the map (a node that
/// cannot be projected does not), each with the `(lat, lon)` of its first node.
fn ways_outside(
    ways: &OsmWays,
    edits: &WayEdits,
    frame: &MapGeo,
    map_size_m: f64,
) -> Vec<(ElementId, (f64, f64))> {
    let on_map = |&(lat, lon): &(f64, f64)| {
        frame
            .to_map(lat, lon)
            .is_ok_and(|(x, y)| (0.0..=map_size_m).contains(&x) && (0.0..=map_size_m).contains(&y))
    };
    edits
        .ways
        .iter()
        .filter(|edit| edit.action != WayAction::Delete)
        .filter_map(|edit| {
            let raw = edit.id.raw()?;
            // `apply_way_edits` returns the ways in id order, so the edited way is found by bisection
            let index = ways.ways.binary_search_by_key(&raw, |w| w.id).ok()?;
            let way = ways.ways.get(index)?;
            let first = *way.points.first()?;
            (!way.points.iter().any(on_map)).then_some((edit.id, first))
        })
        .collect()
}

/// One placement of a graph: the pieces, the junction heights and the profiles of the roads.
pub struct Placed {
    /// The placed objects.
    pub net: PlacedNetwork,
    /// The junctions and their heights.
    pub junctions: Junctions,
    /// The side slope of the original ground at each road of `net`.
    pub side: Vec<f64>,
    /// The height profiles.
    pub profiles: Profiles,
}

/// Places `graph` on `base` and solves the heights of the roads.
///
/// # Errors
/// A stretch that cannot be fitted, or [`BuildError::Profile`] when the height solve reports no solution or
/// finds a road without ground data.
pub fn place_once(
    graph: &RoadGraph,
    catalog: &PieceCatalog,
    base: &Heightmap,
) -> Result<Placed, BuildError> {
    place_once_with(graph, catalog, base, &[], &[], &[], &[])
}

/// [`place_once`] with the smoothed lots and the cut access roads of the lot step: an entry becomes a
/// [`JunctionKind::LotEntry`] at the placed end of its access road, held to the lot's surface, and the ground target
/// of a joint over a lot is the lot's surface there (see [`add_lot_entries`]).
///
/// `lines` are the bridge lines of the graph's OpenStreetMap bridges on an embankment (see [`BridgeFit::line`]): the
/// ground target of a joint whose roads are all of one line's stretches is the line's height there, and so is the
/// end of a deck on one of them, so that the road before and after a part does not follow the gap it crosses.
/// `levelled` are the crossings that were levelled into a plain junction (see
/// [`naves_core::roadnet::level_low_crossings`]): the junction at each of them whose bridge road ranks at or above the
/// road below takes the bridge's line as its ground target.
///
/// # Errors
/// As [`place_once`].
pub fn place_once_with(
    graph: &RoadGraph,
    catalog: &PieceCatalog,
    base: &Heightmap,
    lots: &[LotSurface],
    entries: &[CutAccess],
    lines: &[BridgeLine],
    levelled: &[Levelled],
) -> Result<Placed, BuildError> {
    let net = place_network(graph, catalog)?;
    let mut junctions = find_junctions(&net, graph, base);
    junctions.bridge_lines = lines.to_vec();
    hold_levelled_crossings(&mut junctions, &net, levelled, base);
    add_lot_entries(&mut junctions, &net, lots, entries, base);
    let side = side_slopes(&net, base);
    // the heights of all roads and junctions are one problem; a bridge over a road keeps its clearance in it
    // what the catalog could not measure it says in its own warnings
    let thickness = |c: &naves_core::roadnet::BridgeOverRoad| crossing_thickness(catalog, c);
    let (profiles, junctions) = solve_clearing(&net, base, &junctions, &side, graph, &thickness)?;
    Ok(Placed {
        net,
        junctions,
        side,
        profiles,
    })
}

/// The road graph of a project before the placement.
pub struct FittedGraph {
    /// The graph of the features without the parts of roads that OpenStreetMap draws twice (see
    /// [`drop_duplicates`]), cleaned (see [`netclean::clean`]) and smoothed when the stage is on (see
    /// [`smooth_graph_in_water`] and [`SMOOTH_ENABLED`]): its bridges are those of OpenStreetMap.
    pub built: RoadGraph,
    /// The same with every OpenStreetMap bridge built from the part that fits it, grown along the straight road
    /// as far as the part needs (see [`fit_bridges_with_water`]).
    pub graph: RoadGraph,
    /// The parts of roads that were dropped as drawn twice.
    pub duplicates: Vec<DroppedDuplicate>,
    /// The short tunnels that a bridge crosses and that are plain roads below it now, each with the bridge and
    /// where it crosses under it (see [`open_underpasses`]).
    pub underpasses: Vec<Underpass>,
    /// The bridges that stand less than [`naves_core::bridgekind::LEVEL_MAX_M`] above a road they cross and are
    /// plain road there, with the road below and the crossing (see
    /// [`naves_core::roadnet::level_low_crossings`]).
    pub levelled: Vec<Levelled>,
    /// The ramps that the levelled crossings made unnecessary and that were dropped (see
    /// [`naves_core::roadnet::drop_levelled_ramps`]).
    pub ramps: Vec<RampDropped>,
    /// What the clean-up of the graph did after that (see [`netclean::clean`]), and the roundabouts that were
    /// collapsed before it.
    pub clean: CleanReport,
    /// What the smoothing of the graph did; `None` when the stage is off ([`SMOOTH_ENABLED`]).
    pub smooth: Option<SmoothReport>,
    /// How long the smoothing took (zero when the stage is off); a measurement, not part of any output.
    pub smooth_time: std::time::Duration,
    /// What road planning did to the graph; `None` when the stage is off ([`REROUTE_ENABLED`]).
    pub reroute: Option<RerouteReport>,
    /// How long road planning took (zero when the stage is off); a measurement, not part of any output.
    pub reroute_time: std::time::Duration,
    /// What the lot stage found and decided; `None` when the stage is off ([`LOTS_ENABLED`]).
    pub lots: Option<LotReport>,
    /// How long the lot stage's own work took (zero when the stage is off): the assessment of the lots (the surface
    /// fits and the water share), their groups and the surface decision. The clean-up is not in it (it runs its own
    /// lot step as its first of five steps), and neither is the terrain shaping or the painting, which are one pass
    /// each with the roads and with the ground. A measurement, not part of any output.
    pub lots_time: std::time::Duration,
    /// What every OpenStreetMap bridge was built from, and why.
    pub bridges: Vec<BridgeFit>,
}

/// Which of the stages that change the roads run: road planning (`reroute_graph`), the smoothing of the road lines
/// (`smooth_graph_in_water`) and the lot stage. Each is on or off as its switch says, but they can be chosen per
/// call, so `road-analysis` runs the combinations with the same binary. The switches are constants, not project
/// settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "one switch per stage, each chosen per call"
)]
pub struct Stages {
    /// Road planning: re-route the tight curves (`REROUTE_ENABLED`).
    pub reroute: bool,
    /// The smoothing of the road lines (`SMOOTH_ENABLED`).
    pub smooth: bool,
    /// The lot stage: car parks, camp sites and similar areas (`LOTS_ENABLED`).
    pub lots: bool,
    /// The vegetation stage: forests, hedges and trees (`VEGETATION_ENABLED`).
    pub vegetation: bool,
    /// The power line stage: poles and wires (`POWER_ENABLED`).
    pub power: bool,
}

impl Stages {
    /// The stages as their switches say: road planning, the smoothing and the vegetation are off until they were
    /// judged, the lot stage is on (`REROUTE_ENABLED`, `SMOOTH_ENABLED`, `LOTS_ENABLED`, `VEGETATION_ENABLED`).
    pub const DEFAULT: Stages = Stages {
        reroute: REROUTE_ENABLED,
        smooth: SMOOTH_ENABLED,
        lots: LOTS_ENABLED,
        vegetation: VEGETATION_ENABLED,
        power: POWER_ENABLED,
    };
}

impl Default for Stages {
    fn default() -> Stages {
        Stages::DEFAULT
    }
}

/// The graph of `features` as it is placed: small roundabouts collapsed, roads drawn twice dropped, the graph
/// cleaned ([`netclean::clean_with`], with the groups of the lots), the lots judged ([`naves_core::lot::assess`] and
/// [`naves_core::lot::surfaces_with_sources`]), road planning the tight curves ([`reroute_graph`], unless
/// [`REROUTE_ENABLED`] is off), smoothed ([`smooth_graph_in_water`], unless [`SMOOTH_ENABLED`] is off) and every
/// OpenStreetMap bridge built from the part that fits it on the original ground `base`.
#[must_use]
///
/// `in_water` tells whether a point of the map is in water: neither the planning nor the smoothing puts a road into
/// water and a lot mostly in water is excluded (see [`naves_core::validate::water_test`]). `streams` are the stream
/// lines in map metres ([`water_lines`]): a route of the planning crosses one only as often as the drawn line does.
/// `lots` are the lot areas of the project ([`naves_core::lot::areas`]); they are read only when [`LOTS_ENABLED`] is
/// on.
pub fn fitted_graph(
    features: &[Feature],
    catalog: &PieceCatalog,
    base: &Heightmap,
    in_water: WaterTest<'_>,
    streams: &[Vec<(f64, f64)>],
    lots: &[LotArea],
) -> FittedGraph {
    fitted_graph_with(
        features,
        catalog,
        base,
        Stages::DEFAULT,
        in_water,
        streams,
        lots,
    )
}

/// [`fitted_graph`] with the stages switched on or off: with all off, the graph is the cleaned graph with the
/// bridges fitted, as it was before the stages existed, and `lots` is `None`.
///
/// The bridges are fitted without water under them ([`fitted_graph_from`] takes the water lines).
#[must_use]
pub fn fitted_graph_with(
    features: &[Feature],
    catalog: &PieceCatalog,
    base: &Heightmap,
    stages: Stages,
    in_water: WaterTest<'_>,
    streams: &[Vec<(f64, f64)>],
    lots: &[LotArea],
) -> FittedGraph {
    fitted_graph_from(
        features,
        catalog,
        base,
        stages,
        in_water,
        streams,
        lots,
        &[],
    )
}

/// Whether the roads have no direction that was tagged: a roundabout and a motorway (the widest class) are one-way
/// without a tag, so only a one-way road of another kind tells that the OSM copy has the `oneway` tags.
fn directions_missing(graph: &RoadGraph) -> bool {
    !graph.stretches.is_empty()
        && graph.stretches.iter().all(|s| {
            s.oneway == naves_core::features::Oneway::No
                || s.roundabout
                || s.family == naves_core::catalog::Family::Asf1
        })
}

/// Logs that the OSM copy has no one-way road besides roundabouts and main roads (motorway, trunk, primary), if the
/// carriageway step is on: a copy made before the tags were kept cannot give any carriageway of a divided road. With
/// the step off the line would only say something that has no effect.
fn note_missing_directions(graph: &RoadGraph, carriageways: bool) {
    if carriageways && directions_missing(graph) {
        tracing::info!(
            "no one-way roads besides roundabouts and main roads (motorway, trunk, primary) in the OSM copy: if it was made before the \
             one-way tags were kept, refresh the import to merge split carriageways"
        );
    }
}

/// [`fitted_graph_with`] with the water lines under the bridges: a water line that crosses an OpenStreetMap bridge
/// (`bridge_water`, the lines of [`bridge_water_lines`]) or a water area on it is something underneath it, so the
/// bridge gets a part over the crossing instead of an embankment filled over the water.
#[must_use]
#[expect(clippy::too_many_arguments, reason = "one input per source and switch")]
pub fn fitted_graph_from(
    features: &[Feature],
    catalog: &PieceCatalog,
    base: &Heightmap,
    stages: Stages,
    in_water: WaterTest<'_>,
    streams: &[Vec<(f64, f64)>],
    lots: &[LotArea],
    bridge_water: &[WaterLine],
) -> FittedGraph {
    fitted_graph_switched(
        features,
        catalog,
        base,
        stages,
        in_water,
        streams,
        lots,
        bridge_water,
        netclean::Switches::DEFAULT,
    )
}

/// The square-join step on the cleaned graph if `on`: a side road at a flat angle is bent to meet its through road
/// square (it needs the catalogue's arcs, so it runs here and not in the clean-up).
fn squared_if(
    on: bool,
    built: RoadGraph,
    clean: netclean::CleanReport,
    catalog: &PieceCatalog,
) -> (RoadGraph, netclean::CleanReport) {
    if on {
        netclean::square_into(&built, clean, &|f| catalog.tightest_arc(f))
    } else {
        (built, clean)
    }
}

/// [`fitted_graph_from`] with the switches of the clean-up's simplification steps as an argument instead of the
/// constants (`ISLANDS_ENABLED` and the others of [`netclean`]). For tests and measurement of a step before it is
/// switched on; there is no command line or project option for it.
#[must_use]
#[expect(clippy::too_many_arguments, reason = "one input per source and switch")]
pub fn fitted_graph_switched(
    features: &[Feature],
    catalog: &PieceCatalog,
    base: &Heightmap,
    stages: Stages,
    in_water: WaterTest<'_>,
    streams: &[Vec<(f64, f64)>],
    lots: &[LotArea],
    bridge_water: &[WaterLine],
    switches: netclean::Switches,
) -> FittedGraph {
    // a roundabout smaller than `ROUNDABOUT_KEEP_M` or than the tightest arc of its surface is a plain crossing
    let (roundabouts_collapsed, roundabouts) =
        collapse_small_rings(&build_graph(features), &|f| catalog.tightest_arc(f));
    // a short tunnel under a bridge is an underpass: a plain road below the bridge, before anything reads the graph
    let (flat, opened) = open_underpasses(&roundabouts_collapsed);
    let underpasses = underpass_bridges(&flat, &opened);
    // a bridge that stands less than LEVEL_MAX_M above a road it crosses is plain road there: the two roads are cut at
    // the crossing and meet in one node, before the clean-up sees the graph. The clean-up keeps a junction it finds
    // (one node, four arms), so the crossing is what the bridges are fitted into.
    let ground = |p: (f64, f64)| f64::from(base.sample(p.0, p.1).height);
    let water = BridgeWater {
        lines: bridge_water,
        in_water,
    };
    let (flat, levelled) = level_low_crossings(&flat, &ground, &water);
    // the ramp that brought one of the two roads up to the other is not needed at a level crossing any more
    let (flat, ramps) = drop_levelled_ramps(&flat, &levelled);
    let (deduplicated, duplicates) = drop_duplicates(&flat);
    note_missing_directions(&deduplicated, switches.carriageways);
    let cell_m = f64::from(base.cell_m);
    // The lots are judged on the graph as the roads come in (the duplicates dropped, before the clean-up takes
    // anything out), and the clean-up gets their groups in the same run: its step 0 removes the roads inside them.
    // The class comes from what that step removed, so it is decided after the clean-up, from the same list of lots
    // and the same road features the graph was built from.
    let started_lots = std::time::Instant::now();
    let (assessed, surfaces): (Vec<Assessed>, Vec<LotSurface>) = if stages.lots {
        naves_core::lot::assess(lots, base, in_water)
    } else {
        (Vec::new(), Vec::new())
    };
    let groups = if stages.lots {
        netclean::lot::groups(&assessed)
    } else {
        Vec::new()
    };
    // the clean-up runs between the lot work and is timed out of it: its lot step is its first, but it is one run
    // with the other four steps and cannot be separated from them
    let started_clean = std::time::Instant::now();
    let (built, clean) =
        netclean::clean_with_switches(&deduplicated, &|f| f.width_m(), cell_m, &groups, switches);
    let (built, mut clean) = squared_if(switches.square, built, clean, catalog);
    let clean_time = started_clean.elapsed();
    clean.roundabouts = roundabouts;
    let decided = if stages.lots {
        naves_core::lot::surfaces_with_sources(&assessed, &deduplicated, &clean, cell_m, features)
    } else {
        Vec::new()
    };
    let lots_time = if stages.lots {
        lot_time(started_lots.elapsed(), Some(clean_time))
    } else {
        std::time::Duration::ZERO
    };
    let (classes, sources): (Vec<(String, SurfaceClass)>, Vec<SurfaceSource>) = decided
        .into_iter()
        .map(|(id, class, source)| ((id, class), source))
        .unzip();
    let lot_report = stages.lots.then_some(LotReport {
        assessed,
        surfaces,
        classes,
        sources,
    });
    // a family without a curve piece has nothing that counts as tight
    let radius =
        |s: &naves_core::roadnet::Stretch| min_radius(catalog, s.family).unwrap_or(f64::INFINITY);
    let (built, reroute, reroute_time) = if stages.reroute {
        let started = std::time::Instant::now();
        let (planned, report) = reroute_graph(
            &built,
            base,
            &radius,
            in_water,
            streams,
            &RerouteParams::default(),
        );
        (planned, Some(report), started.elapsed())
    } else {
        (built, None, std::time::Duration::ZERO)
    };
    let (built, smooth, smooth_time) = if stages.smooth {
        let started = std::time::Instant::now();
        let (smoothed, report) =
            smooth_graph_in_water(&built, &radius, in_water, &SmoothParams::default());
        (smoothed, Some(report), started.elapsed())
    } else {
        (built, None, std::time::Duration::ZERO)
    };
    let (graph, bridges) = fit_bridges_with_water(
        &built,
        &|site| choose(catalog, site),
        &ground,
        &water,
        &levelled,
    );
    FittedGraph {
        built,
        graph,
        duplicates,
        underpasses,
        levelled,
        ramps,
        clean,
        smooth,
        smooth_time,
        reroute,
        reroute_time,
        lots: lot_report,
        lots_time,
        bridges,
    }
}

/// The bridge each stretch of `opened` (see [`open_underpasses`]) passes under, as the underpass, the bridge by
/// stretch id and where the two cross; the bridge is empty and the place is the first point of the tunnel where the
/// graph has none over it.
fn underpass_bridges(graph: &RoadGraph, opened: &[String]) -> Vec<Underpass> {
    let above = |under: usize| {
        graph
            .stretches
            .iter()
            .enumerate()
            .filter(|(_, s)| s.bridge)
            .find_map(|(j, s)| {
                crossings_under(graph, j)
                    .into_iter()
                    .find(|c| c.lower == under)
                    .map(|c| (s.id.clone(), c.at))
            })
    };
    opened
        .iter()
        .filter_map(|id| {
            let under = graph.stretches.iter().position(|s| &s.id == id)?;
            let start = graph
                .stretches
                .get(under)
                .and_then(|s| s.points.first().copied());
            let (bridge, at) = above(under).unwrap_or((String::new(), start?));
            Some(Underpass {
                stretch: id.clone(),
                bridge,
                at,
            })
        })
        .collect()
}

/// The length of the bridge model a bridge over a dip on a road of `family` gets.
fn model_length(catalog: &PieceCatalog, family: naves_core::catalog::Family) -> Option<f64> {
    longest_bridge(catalog, family).map(|model| model.length)
}

/// The roads as they are built: the final graph, its placement and what was decided about the dips.
pub struct RoadPlan {
    /// The graph the roads were placed from: with the bridge spans over dips cut in.
    pub graph: RoadGraph,
    /// The final placement.
    pub placed: Placed,
    /// The dips of the first placement and what was decided about each.
    pub first_round: Vec<(Dip, DipAction)>,
    /// The dips of the final placement and what is done about each: never `Bridge`, a bridge is cut in once.
    pub dips: Vec<(Dip, DipAction)>,
    /// Whether the roads were placed a second time with bridges over dips.
    pub placed_twice: bool,
}

/// Places the roads and decides what to do about each dip: the order is fixed. Place the graph with the
/// bridges of OpenStreetMap, find the dips, and where a bridge fits cut it into the graph and place again;
/// there are no further rounds, the dips that are left are only told apart into fill and report.
///
/// `water` are the streams in map metres and `lakes` the areas of the project, which tell whether a dip lies
/// over water. `lots` are the lot areas ([`naves_core::lot::areas`]); with the lot stage on
/// ([`Stages::DEFAULT`]), their entry junctions and through-road ground targets go into the placement (see
/// [`place_once_with`]).
///
/// # Errors
/// A stretch that cannot be fitted, or [`BuildError::Profile`] when the height solve reports no solution or
/// finds a road without ground data.
#[expect(
    clippy::too_many_arguments,
    reason = "one input per source and switch, as the placement needs them"
)]
pub fn plan_roads(
    features: &[Feature],
    catalog: &PieceCatalog,
    base: &Heightmap,
    water: &[Vec<(f64, f64)>],
    lakes: &[LandPolygon],
    frame: &MapGeo,
    lots: &[LotArea],
    progress: &dyn Fn(&str),
) -> Result<RoadPlan, BuildError> {
    plan_roads_with(
        features,
        catalog,
        base,
        water,
        lakes,
        frame,
        Stages::DEFAULT,
        lots,
        progress,
    )
}

/// [`plan_roads`] with the stages switched on or off.
///
/// The dips are found against `water` as well. The build passes the wider [`bridge_water_lines`] there, which counts
/// ditches and drains as water under a dip.
///
/// # Errors
/// As [`plan_roads`].
#[expect(clippy::too_many_arguments, reason = "one input per source and switch")]
pub fn plan_roads_with(
    features: &[Feature],
    catalog: &PieceCatalog,
    base: &Heightmap,
    water: &[Vec<(f64, f64)>],
    lakes: &[LandPolygon],
    frame: &MapGeo,
    stages: Stages,
    lots: &[LotArea],
    progress: &dyn Fn(&str),
) -> Result<RoadPlan, BuildError> {
    plan_roads_switched(
        features,
        catalog,
        base,
        water,
        lakes,
        frame,
        stages,
        lots,
        netclean::Switches::DEFAULT,
        progress,
    )
}

/// [`plan_roads_with`] with the switches of the clean-up's simplification steps as an argument instead of the
/// constants (see [`fitted_graph_switched`]). For measurement of a step before it is switched on.
///
/// # Errors
/// As [`plan_roads`].
#[expect(clippy::too_many_arguments, reason = "one input per source and switch")]
pub fn plan_roads_switched(
    features: &[Feature],
    catalog: &PieceCatalog,
    base: &Heightmap,
    water: &[Vec<(f64, f64)>],
    lakes: &[LandPolygon],
    frame: &MapGeo,
    stages: Stages,
    lots: &[LotArea],
    switches: netclean::Switches,
    progress: &dyn Fn(&str),
) -> Result<RoadPlan, BuildError> {
    plan_roads_from(
        features,
        catalog,
        base,
        water,
        water,
        &[],
        lakes,
        frame,
        stages,
        lots,
        switches,
        progress,
    )
}

/// [`plan_roads_with`] with the water the dips are found against given apart from the water road planning avoids:
/// a dip over `dips_water` is reported rather than filled ([`naves_core::dips::decide`]), and `water` is what road
/// planning keeps a route from crossing more often than the drawn line does. `bridge_water` are the water lines
/// under the OpenStreetMap bridges ([`bridge_water_lines`]): a line that crosses a bridge is something underneath
/// it, so the bridge is split around the part that spans it (see [`fit_bridges_with_water`]).
#[expect(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "one input per source and switch; the steps read in the order the build takes them"
)]
fn plan_roads_from(
    features: &[Feature],
    catalog: &PieceCatalog,
    base: &Heightmap,
    water: &[Vec<(f64, f64)>],
    dips_water: &[Vec<(f64, f64)>],
    bridge_water: &[WaterLine],
    lakes: &[LandPolygon],
    frame: &MapGeo,
    stages: Stages,
    lots: &[LotArea],
    switches: netclean::Switches,
    progress: &dyn Fn(&str),
) -> Result<RoadPlan, BuildError> {
    let FittedGraph {
        graph: widened,
        duplicates,
        underpasses,
        levelled,
        ramps,
        clean,
        smooth,
        smooth_time,
        reroute,
        reroute_time,
        lots: lot_report,
        lots_time,
        bridges,
        ..
    } = fitted_graph_switched(
        features,
        catalog,
        base,
        stages,
        &water_test(lakes, frame),
        water,
        lots,
        bridge_water,
        switches,
    );
    if reroute.is_some() {
        progress(&format!(
            "Planning the tight curves ({:.1} s)",
            reroute_time.as_secs_f64()
        ));
    }
    if smooth.is_some() {
        progress(&format!(
            "Smoothing the road lines ({:.1} s)",
            smooth_time.as_secs_f64()
        ));
    }
    if lot_report.is_some() {
        progress(&format!(
            "Assessing the lots ({:.1} s)",
            lots_time.as_secs_f64()
        ));
    }
    // an entry whose node a later clean-up step took away gets no junction (the count is in the clean-up's report).
    // The filter runs on the graph the placement gets: the smoothing and the bridge fitting come after the clean-up,
    // and an entry they dropped would be filtered here but not counted there.
    let surfaces: &[LotSurface] = lot_report
        .as_ref()
        .map_or(&[], |report| report.surfaces.as_slice());
    let entries = surviving_entries(&widened, &clean.lot_access);
    // the bridge lines of the bridges on an embankment: the height solve holds their road and the ends of their decks
    // to them (see `place_once_with`)
    let lines: Vec<BridgeLine> = bridges.iter().filter_map(|fit| fit.line.clone()).collect();
    let first = place_once_with(
        &widened, catalog, base, surfaces, &entries, &lines, &levelled,
    )?;
    let dips = |graph: &RoadGraph, placed: &Placed, bridges: bool| {
        find_dips(
            graph,
            &placed.net,
            &placed.profiles,
            base,
            dips_water,
            lakes,
            frame,
        )
        .into_iter()
        .map(|dip| {
            let length = bridges
                .then(|| graph.stretches.get(dip.stretch))
                .flatten()
                .and_then(|s| model_length(catalog, s.family));
            let (action, span) = decide(&dip, graph, length);
            (dip, action, span)
        })
        .collect::<Vec<_>>()
    };
    let decided = dips(&widened, &first, true);
    let spans: Vec<_> = decided.iter().filter_map(|d| d.2.clone()).collect();
    let first_round: Vec<(Dip, DipAction)> = decided.into_iter().map(|d| (d.0, d.1)).collect();
    let (graph, mut placed, dips, placed_twice) = if spans.is_empty() {
        (widened.clone(), first, first_round.clone(), false)
    } else {
        progress("Placing the roads again with bridges over the dips");
        let graph = with_bridge_spans(&widened, &spans);
        // a span splits a stretch and adds nodes; an entry's node stays as it is, and a bridge line's stretches keep
        // their ids (the part before a span keeps the id of the stretch it was cut from)
        let placed = place_once_with(&graph, catalog, base, surfaces, &entries, &lines, &levelled)?;
        // the dips that are left cannot be bridged any more
        let left = dips(&graph, &placed, false)
            .into_iter()
            .map(|d| (d.0, d.1))
            .collect();
        (graph, placed, left, true)
    };
    placed.net.duplicates = duplicates;
    placed.net.underpasses = underpasses;
    placed.net.levelled = levelled;
    placed.net.ramps = ramps;
    // an access road the placement dropped behind its cut gets no entry junction either: count it as a lost entry
    // and keep it for the finding (`road_in_lot_dropped`), as the clean-up does for an entry whose node went
    let unplaced = naves_core::netclean::entries_without_road(&placed.net, &entries);
    let mut clean = clean;
    clean.lot_entries_lost += unplaced.len();
    clean.lot_access_unplaced = unplaced;
    placed.net.clean = clean;
    placed.net.smooth = smooth;
    placed.net.reroute = reroute;
    placed.net.lots = lot_report;
    placed.net.bridge_fits = bridges;
    mark_placed(&mut placed.net.bridge_fits, &placed.net.roads, &widened);
    Ok(RoadPlan {
        graph,
        placed,
        first_round,
        dips,
        placed_twice,
    })
}

#[expect(clippy::too_many_arguments, reason = "one input per source and switch")]
fn place_roads(
    read: &Read,
    lots: &[LotArea],
    lakes: &[LandPolygon],
    base: &Heightmap,
    held: &[bool],
    frame: &MapGeo,
    tools: &Tools,
    stages: Stages,
    height_solve: HeightSolve,
    progress: &dyn Fn(&str),
) -> Result<Roads, BuildError> {
    let features = &read.features;
    let has_roads = features
        .iter()
        .any(|f| matches!(f.kind, FeatureKind::Road { .. }));
    if !has_roads {
        // the stage is on: the lots (or their absence) are reported like any other build, never as "off"
        if stages.lots {
            return lots_only(lots, features, lakes, base, held, frame, progress);
        }
        return Ok(empty_roads());
    }
    progress("Reading the road pieces of the game");
    let catalog = road_catalog(tools, &tools.cache_dir)?;
    progress("Placing the roads");
    // a dip over a ditch or a drain is reported rather than filled, so the dips read the wider set of water lines
    // while road planning keeps the streams, rivers and canals
    let bridge_water: Vec<Vec<(f64, f64)>> = read
        .bridge_water
        .iter()
        .map(|line| line.points.clone())
        .collect();
    let plan = plan_roads_from(
        features,
        &catalog,
        base,
        &read.water,
        &bridge_water,
        &read.bridge_water,
        lakes,
        frame,
        stages,
        lots,
        netclean::Switches::DEFAULT,
        progress,
    )?;
    progress("Shaping the terrain to the roads");
    let Placed {
        net,
        junctions,
        profiles,
        ..
    } = plan.placed;
    let patches = level_patches(&junctions, f64::from(base.cell_m));
    // the lots' smooth ground is a polygon patch beside the discs of the junctions
    let lot_patches = net
        .lots
        .as_ref()
        .map_or_else(Vec::new, |report| area_patches(&report.surfaces));
    // the ground under every placed deck is shaped for it, from the deck as placed
    let spans = bridge_spans(&net, &profiles.strips, &catalog, &plan.graph);
    let (conformed, profiles, grid_findings) = match height_solve {
        HeightSolve::Joints => (
            conform_held(
                base,
                &earthwork_strips(&profiles.strips, &net, &plan.graph),
                &patches,
                &lot_patches,
                &spans,
                held,
            )?,
            profiles,
            Vec::new(),
        ),
        HeightSolve::Grid => solved_grid(
            base,
            &net,
            &plan.graph,
            &profiles,
            &junctions,
            &lot_patches,
            &spans,
            &catalog,
            held,
        )?,
    };
    Ok(Roads {
        net,
        graph: plan.graph,
        profiles,
        junctions,
        conformed: Some(conformed),
        catalog: Some(catalog),
        dips: plan.dips,
        grid_findings,
    })
}

/// The terrain shaped to the roads by the grid height solve (`[roads] height_solve = "grid"`): the lots' ground
/// shaped first, then the heights of the terrain vertices around the roads solved as one problem, so that the result
/// is the terrain the game gets (see [`naves_core::gridsolve`]).
///
/// Beside the terrain come the roads as the solved terrain carries them, with the same joints and the heights the game
/// reads there ([`naves_core::gridsolve::GridSolved::profiles`]), so that the objects stand on the terrain that was
/// built, and the findings of the solve: one per rule and 50 m square, for the build's violations. A bridge over a
/// road keeps its clearance in the solve with the deck's thickness from the catalog.
///
/// # Errors
/// [`BuildError::Conform`] when the lots' ground cannot be shaped, [`BuildError::GridSolve`] when the solve cannot be
/// worked on or has no solution.
#[expect(
    clippy::too_many_arguments,
    reason = "one input per part of the network"
)]
fn solved_grid(
    base: &Heightmap,
    net: &PlacedNetwork,
    graph: &RoadGraph,
    profiles: &Profiles,
    junctions: &Junctions,
    lot_patches: &[AreaPatch],
    spans: &[BridgeSpan],
    catalog: &PieceCatalog,
    held: &[bool],
) -> Result<(Conformed, Profiles, Vec<Violation>), BuildError> {
    let lot_shaped = conform_held(base, &[], &[], lot_patches, &[], held)?;
    let crossings: Vec<GridCrossing> = over_crossings(graph)
        .iter()
        .filter_map(|c| {
            let upper = graph.stretches.get(c.upper)?;
            let lower = graph.stretches.get(c.lower)?;
            let thickness = crossing_thickness(
                catalog,
                &BridgeOverRoad {
                    upper,
                    lower,
                    crossing: c,
                },
            )?;
            Some(GridCrossing {
                stretch: upper.id.clone(),
                at: c.at,
                thickness,
            })
        })
        .collect();
    // Náves has no water surfaces yet, so the solve is given none: a road in water is found by the checks
    let solved = solve_grid(&GridInput {
        base: &lot_shaped.heightmap,
        net,
        strips: &profiles.strips,
        held,
        junctions,
        spans,
        crossings: &crossings,
        water_level: &|_, _| None,
    })?;
    let mut max_cut = 0.0_f32;
    let mut max_fill = 0.0_f32;
    for (shaped, ground) in solved.heightmap.h.iter().zip(&base.h) {
        max_cut = max_cut.max(ground - shaped);
        max_fill = max_fill.max(shaped - ground);
    }
    // the decks the solve chose, as the roads now carry them: the build's bridge checks measure the solved terrain
    // against them, the same way they measure the shaped terrain of the per-joint solve
    let solved_spans = bridge_spans(net, &solved.profiles.strips, catalog, graph);
    let buried = buried_in_decks(&solved_spans, &solved.heightmap)?;
    let floating = floating_posts(&solved_spans, &solved.heightmap);
    let conformed = Conformed {
        heightmap: solved.heightmap,
        max_cut_m: max_cut,
        max_fill_m: max_fill,
        // the solve reports what it could not keep as findings, not as conflicts, and it has no earthwork that could
        // be capped; what is buried in a deck and which post floats are measured above, on the solved terrain
        conflicts: Vec::new(),
        capped: Vec::new(),
        buried,
        floating,
    };
    Ok((
        conformed,
        solved.profiles,
        grid_violations(&solved.findings),
    ))
}

/// The roads of a project that has none: nothing placed, nothing shaped.
fn empty_roads() -> Roads {
    Roads {
        net: PlacedNetwork::default(),
        graph: RoadGraph::default(),
        profiles: Profiles::default(),
        junctions: Junctions::default(),
        conformed: None,
        catalog: None,
        dips: Vec::new(),
        grid_findings: Vec::new(),
    }
}

/// The lot stage's own time, from two clock readings: the span from the assessment to the surface decision, less the
/// clean-up that ran inside it (`None` when the path runs no clean-up). The terrain shaping and the painting happen
/// after the span, so neither is in it. The clocks are not injected, but both paths read them at the same points
/// around their lot work, and the subtraction is what this is: tested with fixed durations, without a clock.
fn lot_time(span: std::time::Duration, clean: Option<std::time::Duration>) -> std::time::Duration {
    span.saturating_sub(clean.unwrap_or_default())
}

/// The lots of a project without any road: their surface classes and their smooth ground, without a placement. The
/// class is decided like the build's, on an empty graph, so a lot with no road of its own is grass unless its tag
/// says otherwise.
fn lots_only(
    lots: &[LotArea],
    features: &[Feature],
    lakes: &[LandPolygon],
    base: &Heightmap,
    held: &[bool],
    frame: &MapGeo,
    progress: &dyn Fn(&str),
) -> Result<Roads, BuildError> {
    let started = std::time::Instant::now();
    let (assessed, surfaces) = naves_core::lot::assess(lots, base, &water_test(lakes, frame));
    let clean = CleanReport::default();
    let decided = naves_core::lot::surfaces_with_sources(
        &assessed,
        &RoadGraph::default(),
        &clean,
        f64::from(base.cell_m),
        features,
    );
    let (classes, sources): (Vec<(String, SurfaceClass)>, Vec<SurfaceSource>) = decided
        .into_iter()
        .map(|(id, class, source)| ((id, class), source))
        .unzip();
    let report = LotReport {
        assessed,
        surfaces,
        classes,
        sources,
    };
    // the time is read before the terrain is shaped: the shaping is not the lot stage's own work, and the roads path
    // measures the same steps (assessment and surface decision, with no clean-up here)
    let lots_time = lot_time(started.elapsed(), None);
    progress(&format!(
        "Assessing the lots ({:.1} s)",
        lots_time.as_secs_f64()
    ));
    let patches = area_patches(&report.surfaces);
    let conformed = conform_held(base, &[], &[], &patches, &[], held)?;
    Ok(Roads {
        net: PlacedNetwork {
            lots: Some(report),
            ..PlacedNetwork::default()
        },
        conformed: Some(conformed),
        ..empty_roads()
    })
}

/// The patches of `junctions`: a circle of the junction's `patch_m` plus one cell on its plane (its height and
/// gradient) under each join, overlay and chain end on a road. A junction piece is already a segment of its
/// strip and gets none.
#[must_use]
pub fn level_patches(junctions: &Junctions, cell_m: f64) -> Vec<LevelPatch> {
    // a junction on a roundabout lies on the ring's plane and gets no patch of its own
    let on_ring = |j: &Junction| {
        junctions
            .rings
            .iter()
            .any(|ring| !ring.stretches.is_disjoint(&j.stretches))
    };
    let mut patches: Vec<LevelPatch> = junctions
        .points
        .iter()
        .filter(|j| {
            matches!(
                j.kind,
                JunctionKind::Join | JunctionKind::Overlay | JunctionKind::EndOnRoad
            ) && !on_ring(j)
        })
        .map(|j| LevelPatch {
            at: j.at,
            radius: j.patch_m + cell_m,
            height: j.height,
            gradient: j.gradient,
            inner_radius: 0.0,
            rank: j.rank,
        })
        .collect();
    // every roundabout is one tilted plane over the band of its road (the ground inside it keeps its height)
    patches.extend(junctions.rings.iter().map(|ring| LevelPatch {
        at: ring.at,
        radius: ring.radius + cell_m,
        inner_radius: (ring.inner_radius - cell_m).max(0.0),
        height: ring.height,
        gradient: ring.gradient,
        rank: ring.rank,
    }));
    patches
}

/// The polygon patches of the smoothed lots: one per group, rank 0 (below every road), the ground shaped to the
/// group's surface (see [`naves_core::conform::AreaPatch`]). The order is the order of `lots`.
#[must_use]
pub fn area_patches(lots: &[LotSurface]) -> Vec<AreaPatch> {
    lots.iter()
        .cloned()
        .map(|surface| AreaPatch { surface, rank: 0 })
        .collect()
}

/// The deck level of every bridge object: the height of the profile at its start.
fn deck_levels(roads: &Roads) -> BTreeMap<ObjectId, f64> {
    let mut levels = BTreeMap::new();
    for strip in &roads.profiles.strips {
        for (position, &road) in strip.slots.iter().enumerate() {
            let Some(placed) = roads.net.roads.get(road) else {
                continue;
            };
            if placed.kind == PlacedKind::Bridge
                && let Some(joint) = strip.joints.get(position)
            {
                // every object of a step of a panel grid lies at the step's level
                for column in 0..placed.abreast.max(1) {
                    levels.insert(road_object_id(placed, column), joint.2);
                }
            }
        }
    }
    levels
}

/// Orders the objects by id; edits that outlived their objects come last, by position.
fn sorted(mut objects: Vec<PlacedObject>) -> Vec<PlacedObject> {
    objects.sort_by(|a, b| {
        a.id.is_none()
            .cmp(&b.id.is_none())
            .then_with(|| a.id.cmp(&b.id))
            .then_with(|| a.x.total_cmp(&b.x))
            .then_with(|| a.y.total_cmp(&b.y))
            .then_with(|| a.model.cmp(&b.model))
    });
    objects
}

/// A bridge replacement matches the span whose middle lies within this of the entry, in map metres.
pub const BRIDGE_MATCH_M: f64 = 25.0;

/// What a bridge of `model` is shown as: the model's name without its folder and extension, or `Concrete panels`
/// for a panel grid, which no single model is.
fn span_kind(model: &str, catalog: Option<&PieceCatalog>) -> String {
    if catalog.is_some_and(|c| c.panels().iter().any(|panel| panel.model == model)) {
        return "Concrete panels".to_string();
    }
    let name = model.rsplit(['\\', '/']).next().unwrap_or(model);
    name.strip_suffix(".p3d").unwrap_or(name).to_string()
}

/// One run of bridge objects as a [`BuiltSpan`]: its ports are where the run enters and where it leaves, and its deck
/// level the one between the level of the first object and of the last (the ground at the middle where the profiles
/// give none).
fn span_of(
    run: &[&PlacedRoad],
    decks: &BTreeMap<ObjectId, f64>,
    heightmap: &Heightmap,
    catalog: Option<&PieceCatalog>,
) -> BuiltSpan {
    let id = run
        .first()
        .map_or_else(String::new, |road| road.slot.stretch.clone());
    let model = run
        .first()
        .map_or_else(String::new, |road| road.model.clone());
    let mut objects = Vec::new();
    let mut levels: Vec<f64> = Vec::new();
    let mut width = 0.0_f64;
    for road in run {
        width = width.max(road.width);
        for column in 0..road.abreast.max(1) {
            let object = road_object_id(road, column);
            if let Some(&level) = decks.get(&object) {
                levels.push(level);
            }
            objects.push(object);
        }
    }
    let ports = match (run.first(), run.last()) {
        (Some(from), Some(to)) => [(from.start.x, from.start.y), (to.end.x, to.end.y)],
        // a run is never empty; a span of no run has no ports
        _ => [(0.0, 0.0), (0.0, 0.0)],
    };
    let [from, to] = ports;
    let length = (to.0 - from.0).hypot(to.1 - from.1);
    let at = (f64::midpoint(from.0, to.0), f64::midpoint(from.1, to.1));
    // the level at each port is the level of the first and of the last object of the run; without one, the ground at
    // the middle
    let (port_decks, deck) = if let (Some(from), Some(to)) = (levels.first(), levels.last()) {
        ([*from, *to], f64::midpoint(*from, *to))
    } else {
        let ground = f64::from(heightmap.sample(at.0, at.1).height);
        ([ground, ground], ground)
    };
    let heading = if length > 0.0 {
        (to.0 - from.0).atan2(to.1 - from.1)
    } else {
        run.first().map_or(0.0, |road| road.start.heading)
    };
    BuiltSpan {
        ways: stretch_ways(&id),
        id,
        at,
        heading,
        length,
        deck,
        width,
        ports,
        port_decks,
        objects,
        kind: span_kind(&model, catalog),
    }
}

/// Every run of bridge objects of `net`, in the order of the network: what a bridge replacement matches, and what
/// the editor lists as the bridges of the map, whether OpenStreetMap drew them or the build put them over a dip.
///
/// A run is one stretch of one bridge: two bridges that follow each other in the network belong to one span each,
/// so a replacement takes the one it was made for.
#[must_use]
pub fn built_spans(
    net: &PlacedNetwork,
    decks: &BTreeMap<ObjectId, f64>,
    heightmap: &Heightmap,
    catalog: Option<&PieceCatalog>,
) -> Vec<BuiltSpan> {
    let mut spans = Vec::new();
    let mut run: Vec<&PlacedRoad> = Vec::new();
    for road in &net.roads {
        if road.kind == PlacedKind::Bridge {
            if run
                .last()
                .is_some_and(|last| last.slot.stretch != road.slot.stretch)
            {
                spans.push(span_of(&run, decks, heightmap, catalog));
                run.clear();
            }
            run.push(road);
        } else if !run.is_empty() {
            spans.push(span_of(&run, decks, heightmap, catalog));
            run.clear();
        }
    }
    if !run.is_empty() {
        spans.push(span_of(&run, decks, heightmap, catalog));
    }
    spans
}

/// Where `at` is on the map, or `None` when it is not on it: the map reaches from 0 to `map_size_m` on both axes.
fn on_map(at: (f64, f64), frame: &MapGeo, map_size_m: f64) -> Option<(f64, f64)> {
    let (x, y) = frame.to_map(at.0, at.1).ok()?;
    ((0.0..=map_size_m).contains(&x) && (0.0..=map_size_m).contains(&y)).then_some((x, y))
}

/// The span a bridge replacement means: among the spans that share a way with the entry, the one whose middle is
/// nearest to `at` within [`BRIDGE_MATCH_M`]; with no such span, the nearest of all within the same distance. A span
/// an earlier entry already replaced is not offered again.
fn matching_span(
    spans: &[BuiltSpan],
    at: (f64, f64),
    ways: &BTreeSet<i64>,
    taken: &BTreeSet<usize>,
) -> Option<usize> {
    let nearest = |shared_only: bool| {
        spans
            .iter()
            .enumerate()
            .filter(|(index, _)| !taken.contains(index))
            .filter(|(_, span)| !shared_only || span.ways.iter().any(|way| ways.contains(way)))
            .filter_map(|(index, span)| {
                let distance = (span.at.0 - at.0).hypot(span.at.1 - at.1);
                (distance <= BRIDGE_MATCH_M).then_some((distance, index))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)))
    };
    nearest(true)
        .or_else(|| nearest(false))
        .map(|(_, index)| index)
}

/// What `edits/objects.toml` places and replaces, in the order the world file gets it.
struct PlacedEdits {
    /// The placed models, by id, then the model that replaced each bridge, by the entry's id.
    objects: Vec<PlacedObject>,
    /// The height of each of `objects`.
    heights: Vec<f32>,
    /// How many of `objects` are placed models.
    placed: usize,
    /// How many of `objects` replaced a bridge.
    replaced_bridges: usize,
    /// The placed models that lie outside the map, with their `(lat, lon)`.
    models_outside: Vec<(u64, (f64, f64))>,
    /// The bridge replacements that lie outside the map, with their `(lat, lon)`.
    bridges_outside: Vec<(u64, (f64, f64))>,
    /// The bridge replacements that found no bridge, with their `(lat, lon)`.
    broken: Vec<(u64, (f64, f64))>,
}

/// What `edits/objects.toml` places and replaces, resolved against the spans the build laid: where each placed model
/// stands and which span each bridge replacement takes. The terrain is fitted to it before anything stands on it.
struct ResolvedEdits<'a> {
    /// The placed models on the map, in the order of their ids: the entry's id, the entry and its `(x, y)` in map
    /// metres.
    models: Vec<(u64, &'a PlacedModel, (f64, f64))>,
    /// The bridge replacements on the map, in the order of their ids: the entry's id, the entry and the span it takes.
    bridges: Vec<(u64, &'a BridgeReplacement, &'a BuiltSpan)>,
    /// The placed models that lie outside the map, with their `(lat, lon)`.
    models_outside: Vec<(u64, (f64, f64))>,
    /// The bridge replacements that lie outside the map, with their `(lat, lon)`.
    bridges_outside: Vec<(u64, (f64, f64))>,
    /// The bridge replacements that found no bridge, with their `(lat, lon)`.
    broken: Vec<(u64, (f64, f64))>,
}

/// Resolves the entries of `edits` against the spans the build laid, in the order of their ids: which models are on
/// the map, at which position, and which span each bridge replacement takes.
///
/// A bridge replacement that lies outside the map or finds no bridge is not resolved and is left in the file; so is a
/// placed model outside the map. The entries are untrusted: nothing here panics.
fn resolve_object_edits<'a>(
    spans: &'a [BuiltSpan],
    edits: &'a ObjectEdits,
    frame: &MapGeo,
    map_size_m: f64,
) -> ResolvedEdits<'a> {
    let mut taken: BTreeSet<usize> = BTreeSet::new();
    let mut bridges = Vec::new();
    let mut bridges_outside = Vec::new();
    let mut broken = Vec::new();
    let mut entries: Vec<&BridgeReplacement> = edits.bridges.iter().collect();
    entries.sort_by_key(|entry| entry.id);
    for entry in entries {
        let Some(at) = on_map(entry.at, frame, map_size_m) else {
            bridges_outside.push((entry.id, entry.at));
            continue;
        };
        let ways: BTreeSet<i64> = entry.ways.iter().filter_map(|way| way.raw()).collect();
        let Some(index) = matching_span(spans, at, &ways, &taken) else {
            broken.push((entry.id, entry.at));
            continue;
        };
        taken.insert(index);
        let Some(span) = spans.get(index) else {
            continue;
        };
        bridges.push((entry.id, entry, span));
    }
    let mut models = Vec::new();
    let mut models_outside = Vec::new();
    let mut entries: Vec<&PlacedModel> = edits.models.iter().collect();
    entries.sort_by_key(|entry| entry.id);
    for entry in entries {
        let Some(at) = on_map(entry.at, frame, map_size_m) else {
            models_outside.push((entry.id, entry.at));
            continue;
        };
        models.push((entry.id, entry, at));
    }
    ResolvedEdits {
        models,
        bridges,
        models_outside,
        bridges_outside,
        broken,
    }
}

/// The blend of the pad under a placed road part, in real metres.
const FIT_PAD_BLEND_M: f64 = 3.0;
/// The length of the pad at a port of a replaced bridge, in map metres: half of it on either side of the port. It
/// belongs to the bridge's game geometry, as the deck width does, not to the project's scale.
const FIT_PORT_LENGTH_M: f64 = 6.0;
/// The blend of the pad at a port of a replaced bridge, in real metres.
const FIT_PORT_BLEND_M: f64 = 10.0;

/// The earthwork of a placed model that does not say: [`Earthwork::Fit`] for a road part (a piece, a junction or a
/// panel), [`Earthwork::None`] for any other model.
fn default_earthwork(model: &str, catalog: Option<&PieceCatalog>) -> Earthwork {
    if catalog.is_some_and(|catalog| catalog.is_road_part(model)) {
        Earthwork::Fit
    } else {
        Earthwork::None
    }
}

/// The rectangle of half `half_length` along `heading` (radians clockwise from north) and half `half_width` across it,
/// around `origin`, in map metres, as `(lat, lon)`; `None` if a corner cannot be projected.
fn turned_rectangle(
    origin: (f64, f64),
    heading: f64,
    half_length: f64,
    half_width: f64,
    frame: &MapGeo,
) -> Option<Vec<(f64, f64)>> {
    let (sin, cos) = heading.sin_cos();
    let mut ring = Vec::with_capacity(4);
    for (along, across) in [
        (-half_length, -half_width),
        (half_length, -half_width),
        (half_length, half_width),
        (-half_length, half_width),
    ] {
        let x = origin.0 + along * sin + across * cos;
        let y = origin.1 + along * cos - across * sin;
        ring.push(frame.to_geo(x, y).ok()?);
    }
    Some(ring)
}

/// A pad levelling `ring` (map metres) to `level` (real metres) with `blend_m` of soft edge, attached to `attached`.
fn fit_pad(id: u64, ring: Vec<(f64, f64)>, blend_m: f64, level: f64, attached: Attached) -> Shape {
    Shape {
        id,
        kind: ShapeKind::Pad,
        ring,
        line: Vec::new(),
        width_m: None,
        target: Some(Height::Level(level)),
        from: None,
        to: None,
        height_m: None,
        blend_m,
        stage: Stage::Finish,
        attached: Some(attached),
        by: By::default(),
    }
}

/// The fit shapes of the models and bridges of `edits/objects.toml`: the earthwork the build makes for them, in
/// `lat`/`lon`, on the `Finish` stage, each attached to its entry and numbered from 1 in the order of the entries.
///
/// A placed road part (a piece, a junction or a panel) gets a pad under its catalog outline at the ground at its
/// origin, [`FIT_PAD_BLEND_M`] of blend. A placed model's earthwork that is left out follows
/// [`default_earthwork`]; with `fit` the ground is shaped to the outline the catalog has for it, and a model without
/// an outline in the catalog gets no shape. A replaced bridge gets a pad at each port, as wide as the deck and
/// [`FIT_PORT_LENGTH_M`] long, at the deck surface there, [`FIT_PORT_BLEND_M`] of blend. `earthwork = "none"` switches
/// either off.
///
/// The heights are read from `heightmap`, which must be the terrain the finish edits made and the fit not yet: a pad
/// leaves the ground at the model's origin as it found it. A model's own `scale` brings its outline, which a catalog
/// gives in the model's game metres, to map metres, as does the deck the bridge was built with: those sizes are not
/// scaled by `project.scale.horizontal`, which says how big the map is, not how big the game's models are. The heights
/// are given back in real metres, which [`apply_terrain_edits`] scales once; a ring's points are map metres, as they
/// are.
fn fit_shapes(
    models: &[(u64, &PlacedModel, (f64, f64))],
    bridges: &[(u64, &BridgeReplacement, &BuiltSpan)],
    catalog: Option<&PieceCatalog>,
    frame: &MapGeo,
    heightmap: &Heightmap,
    scale: &Scale,
) -> TerrainEdits {
    let mut edits = TerrainEdits::default();
    let mut id = 1_u64;
    let mut shapes = Vec::new();
    for (entry_id, entry, origin) in models {
        let earthwork = entry
            .earthwork
            .unwrap_or_else(|| default_earthwork(&entry.model, catalog));
        if earthwork != Earthwork::Fit {
            continue;
        }
        let Some(outline) = catalog.and_then(|catalog| catalog.footprint(&entry.model)) else {
            continue;
        };
        // the outline is in the model's game metres, centred on its origin, its length along the local x axis; those
        // are map metres, so only the model's own scale comes on top, turned by the yaw
        let unit = entry.scale;
        let (sin, cos) = entry.yaw_deg.to_radians().sin_cos();
        let mut ring = Vec::with_capacity(outline.len());
        for &(x, y) in &outline {
            let east = origin.0 + unit * (x * sin + y * cos);
            let north = origin.1 + unit * (x * cos - y * sin);
            let Ok(at) = frame.to_geo(east, north) else {
                ring.clear();
                break;
            };
            ring.push(at);
        }
        let ground = f64::from(heightmap.sample(origin.0, origin.1).height);
        if ring.len() >= 3 {
            shapes.push(fit_pad(
                id,
                ring,
                FIT_PAD_BLEND_M,
                height_in_metres(ground, scale.height),
                Attached::Model(*entry_id),
            ));
            id += 1;
        }
    }
    for (entry_id, entry, span) in bridges {
        if entry.earthwork != Earthwork::Fit {
            continue;
        }
        // the pad at a port is as wide as the deck, which the build made in game metres: map metres, like the length
        let half_length = FIT_PORT_LENGTH_M / 2.0;
        let half_width = span.width / 2.0;
        for (port, deck) in span.ports.iter().zip(span.port_decks) {
            let Some(ring) = turned_rectangle(*port, span.heading, half_length, half_width, frame)
            else {
                continue;
            };
            shapes.push(fit_pad(
                id,
                ring,
                FIT_PORT_BLEND_M,
                height_in_metres(deck, scale.height),
                Attached::Bridge(*entry_id),
            ));
            id += 1;
        }
    }
    edits.next_id = id;
    edits.shapes = shapes;
    edits
}

/// A height of the heightmap, which is in map metres, in the real metres a terrain edit is given in.
fn height_in_metres(height: f64, height_scale: f64) -> f64 {
    if height_scale > 0.0 {
        height / height_scale
    } else {
        height
    }
}

/// Places the models of `resolved` and replaces whole bridges by their entries, taking the objects of a replaced span
/// out of `generated`, and returns what the world file gets.
///
/// `heightmap` is the terrain the fit shapes made: a placed model stands on the ground at its position, a replaced
/// bridge at the deck less the model's deck height. `height_scale` is the project's height multiplier: an offset in
/// metres is that many map metres times it.
fn apply_object_edits(
    generated: &mut Vec<GeneratedObject>,
    resolved: ResolvedEdits,
    heightmap: &Heightmap,
    height_scale: f64,
    catalog: Option<&PieceCatalog>,
) -> PlacedEdits {
    let mut gone: BTreeSet<ObjectId> = BTreeSet::new();
    let mut replaced: Vec<PlacedObject> = Vec::new();
    let mut replaced_heights: Vec<f32> = Vec::new();
    for (_, entry, span) in &resolved.bridges {
        // a bridge replacement is laid at the model's own size and is never stretched to its span, so a model that is
        // longer than the span reaches into the ground at its ends
        let scale = 1.0;
        let model = catalog.and_then(|c| c.bridges().iter().find(|b| b.model == entry.model));
        let deck = span.deck + entry.offset_m * height_scale;
        let height = model.map_or(deck, |model| bridge_object_height(deck, model, scale));
        let yaw = entry.yaw_deg.map_or(span.heading, f64::to_radians);
        gone.extend(span.objects.iter().cloned());
        replaced.push(PlacedObject {
            id: None,
            model: entry.model.clone(),
            x: span.at.0,
            y: span.at.1,
            yaw,
            scale,
        });
        replaced_heights.push(narrow(height));
    }
    generated.retain(|object| !gone.contains(&object.id));

    let mut objects = Vec::with_capacity(resolved.models.len());
    let mut heights = Vec::with_capacity(resolved.models.len());
    for (_, entry, (x, y)) in &resolved.models {
        let offset = match entry.height {
            HeightMode::Ground => 0.0,
            HeightMode::Offset(metres) => metres * height_scale,
        };
        let ground = f64::from(heightmap.sample(*x, *y).height);
        objects.push(PlacedObject {
            id: None,
            model: entry.model.clone(),
            x: *x,
            y: *y,
            yaw: entry.yaw_deg.to_radians(),
            scale: entry.scale,
        });
        heights.push(narrow(ground + offset));
    }
    let placed = objects.len();
    let replaced_bridges = replaced.len();
    objects.extend(replaced);
    heights.extend(replaced_heights);
    PlacedEdits {
        objects,
        heights,
        placed,
        replaced_bridges,
        models_outside: resolved.models_outside,
        bridges_outside: resolved.bridges_outside,
        broken: resolved.broken,
    }
}

fn object_heights(
    objects: &[PlacedObject],
    heightmap: &Heightmap,
    decks: &BTreeMap<ObjectId, f64>,
    catalog: Option<&PieceCatalog>,
    generated: &[GeneratedObject],
) -> Vec<f32> {
    // the first generated object of each id, as a linear search would find it
    let mut by_id: BTreeMap<&ObjectId, &GeneratedObject> = BTreeMap::new();
    for object in generated {
        by_id.entry(&object.id).or_insert(object);
    }
    objects
        .iter()
        .map(|object| {
            let ground = heightmap.sample(object.x, object.y).height;
            let deck = object.id.as_ref().and_then(|id| decks.get(id));
            // a replaced bridge is no longer the bridge the deck level belongs to
            let original = object.id.as_ref().and_then(|id| by_id.get(id).copied());
            let bridge: Option<&BridgeModel> = catalog.and_then(|c| {
                c.bridges().iter().find(|b| {
                    original.is_some_and(|g| g.model == b.model) && object.model == b.model
                })
            });
            // a panel is the object the grid was laid with, at its own scale
            let panel = catalog.is_some_and(|c| {
                c.panels().iter().any(|p| {
                    original.is_some_and(|g| g.model == p.model) && object.model == p.model
                })
            });
            match (deck, bridge) {
                (Some(level), Some(model)) => {
                    narrow(bridge_object_height(*level, model, object.scale))
                }
                (Some(level), None) if panel => narrow(panel_object_height(*level, object.scale)),
                _ => ground,
            }
        })
        .collect()
}

fn narrow(v: f64) -> f32 {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "world file heights are 32 bit floats"
    )]
    let narrowed = v as f32;
    narrowed
}

/// The classes the lots are painted with, from the decided ones: a lot keeps [`SurfaceClass::Tarmac`] only where its
/// own OpenStreetMap `surface` tag says paved ([`SurfaceSource::Tag`]). A lot that only the roads that serve it or a
/// street beside it made paved is painted [`SurfaceClass::Soil`]: those tags say something about the road, not about
/// the lot, and a car park of gravel or grass beside an asphalt street is the usual case. Every other class stays as
/// decided, and the order and the ids stay as they are.
///
/// Painted tarmac fights for one of the four slots of a tile's palette like any other class
/// ([`crate::layers::tile_palette`]) and is drawn with its nearest class, soil, where it does not make the four.
///
/// # Panics
/// Never; entries of a report whose `sources` are shorter than its `classes` are painted soil.
#[must_use]
pub fn lot_classes(report: &LotReport) -> Vec<(String, SurfaceClass)> {
    report
        .classes
        .iter()
        .enumerate()
        .map(|(index, (id, class))| {
            let paved_by_its_tag = report.sources.get(index).copied() == Some(SurfaceSource::Tag);
            let painted = match class {
                SurfaceClass::Tarmac if !paved_by_its_tag => SurfaceClass::Soil,
                decided => *decided,
            };
            (id.clone(), painted)
        })
        .collect()
}

/// Paints the lots on the ground: every lot of `areas` that has a class in `decided` (the outer ring less its holes,
/// even-odd, one `SurfaceGrid::fill_polygon` each), the largest first and in the order of the ids among equals, so
/// that a car park inside a camp site shows on top of it. The order of `areas` and `decided` does not matter. A lot
/// without a decision is not painted and a decision without a lot is ignored.
pub fn paint_lots(
    surfaces: &mut SurfaceGrid,
    areas: &[LotArea],
    decided: &[(String, SurfaceClass)],
) {
    let mut lots: Vec<(&LotArea, SurfaceClass)> = areas
        .iter()
        .filter_map(|area| {
            decided
                .iter()
                .find(|(id, _)| *id == area.id)
                .map(|(_, class)| (area, *class))
        })
        .collect();
    lots.sort_by(|a, b| {
        b.0.area_m2
            .total_cmp(&a.0.area_m2)
            .then_with(|| a.0.id.cmp(&b.0.id))
    });
    for (area, class) in lots {
        surfaces.fill_polygon(&area.outer, &area.holes, class);
    }
}

/// Whether every point of a path, sampled every metre along the line (its vertices included), lies in some lot of
/// `lots` or within [`LOT_INSIDE_TOL_M`] of its edge. It may pass from one lot into another that touches it: the lots
/// of one group share one surface.
fn path_in_lot(points: &[(f64, f64)], lots: &[LotArea]) -> bool {
    let mut samples: Vec<(f64, f64)> = points.to_vec();
    for pair in points.windows(2) {
        if let [a, b] = pair {
            let length = (b.0 - a.0).hypot(b.1 - a.1);
            if !length.is_finite() {
                return false;
            }
            let steps = length.ceil().clamp(1.0, 1.0e5);
            let mut i = 1.0;
            while i < steps {
                let f = i / steps;
                samples.push((a.0 + (b.0 - a.0) * f, a.1 + (b.1 - a.1) * f));
                i += 1.0;
            }
        }
    }
    !samples.is_empty()
        && samples.iter().all(|&p| {
            lots.iter()
                .any(|lot| contains(lot, p) || edge_distance(lot, p) <= LOT_INSIDE_TOL_M)
        })
}

/// Paints the paths with lots: a path that is a street of a lot (`street: true`: a driveway or a parking aisle) and lies
/// wholly in the lots (every point of its line, not only its vertices, in some lot of `lots` or within
/// [`LOT_INSIDE_TOL_M`] of its edge) is not painted, the lot's own surface is the ground there. A street may pass from
/// one lot into another that touches it. Every other path, a footway through a lot included, a street that leaves the
/// lots and one that runs between two lots with a gap, is painted as before. `lots` are the lots that are painted (those
/// with a decision): pass no lot that is excluded. Paint the lots first.
pub fn paint_paths_with(surfaces: &mut SurfaceGrid, features: &[Feature], lots: &[LotArea]) {
    for feature in features {
        if let FeatureKind::Path { width_m, street } = feature.kind {
            if street && path_in_lot(&feature.points, lots) {
                continue;
            }
            surfaces.stroke_hard(&feature.points, width_m, SurfaceClass::Soil);
        }
    }
}

/// Paints the road beds on the ground: under every road piece, junction and end cap that was placed, along
/// the piece itself (the fitted pieces may lie some metres from the OpenStreetMap line, and the arms of a
/// junction leave it at right angles), with the piece's own width and 2 m more. Bridge models
/// get no bed. A stretch that is neither a bridge nor a tunnel and has nothing placed at all gets its bed
/// along its OpenStreetMap line, as wide as the catalog's first piece of its family (or the family's
/// nominal width without a catalog).
pub fn paint_roads(
    surfaces: &mut SurfaceGrid,
    graph: &RoadGraph,
    net: &PlacedNetwork,
    catalog: Option<&PieceCatalog>,
) {
    let placed: BTreeSet<&str> = net.roads.iter().map(|r| r.slot.stretch.as_str()).collect();
    for road in &net.roads {
        if road.kind == PlacedKind::Bridge {
            continue;
        }
        surfaces.stroke_hard(
            &[(road.start.x, road.start.y), (road.end.x, road.end.y)],
            road.width + ROAD_BED_MARGIN_M,
            SurfaceClass::Soil,
        );
    }
    for stretch in &graph.stretches {
        if stretch.tunnel || stretch.bridge || placed.contains(stretch.id.as_str()) {
            continue;
        }
        let width = catalog
            .and_then(|c| c.pieces(stretch.family).first())
            .map_or(stretch.family.width_m(), |p| p.width);
        surfaces.stroke_hard(
            &stretch.points,
            width + ROAD_BED_MARGIN_M,
            SurfaceClass::Soil,
        );
    }
}

fn polyline_distance(points: &[(f64, f64)], at: (f64, f64)) -> f64 {
    points
        .windows(2)
        .filter_map(|pair| match pair {
            [from, to] => {
                let (dx, dy) = (to.0 - from.0, to.1 - from.1);
                let length2 = dx * dx + dy * dy;
                let along = if length2 > 0.0 {
                    (((at.0 - from.0) * dx + (at.1 - from.1) * dy) / length2).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                Some((at.0 - from.0 - along * dx).hypot(at.1 - from.1 - along * dy))
            }
            _ => None,
        })
        .fold(f64::INFINITY, f64::min)
}

fn statistics(
    roads: &Roads,
    pieces: &[PieceCheck],
    steep_paths: &[naves_core::checks::SteepPathSection],
) -> RoadStats {
    let mut stats = RoadStats {
        stretches: roads.graph.stretches.len(),
        pieces: roads.net.roads.len(),
        max_cut_m: roads.conformed.as_ref().map_or(0.0, |c| c.max_cut_m),
        max_fill_m: roads.conformed.as_ref().map_or(0.0, |c| c.max_fill_m),
        ..RoadStats::default()
    };
    for stretch in &roads.graph.stretches {
        let length: f64 = stretch
            .points
            .windows(2)
            .map(|p| match p {
                [a, b] => (b.0 - a.0).hypot(b.1 - a.1),
                _ => 0.0,
            })
            .sum();
        *stats
            .km_by_family
            .entry(format!("{:?}", stretch.family).to_lowercase())
            .or_insert(0.0) += length / 1000.0;
    }
    let open: std::collections::BTreeSet<&str> =
        roads.net.gaps.iter().map(|g| g.stretch.as_str()).collect();
    stats.open = open.len();
    stats.closed = stats.stretches.saturating_sub(stats.open);
    let by_id: BTreeMap<&str, &naves_core::roadnet::Stretch> = roads
        .graph
        .stretches
        .iter()
        .map(|s| (s.id.as_str(), s))
        .collect();
    let mut deviations: Vec<f64> = roads
        .net
        .roads
        .iter()
        .filter(|r| r.kind == PlacedKind::Piece)
        .filter_map(|r| {
            by_id
                .get(r.slot.stretch.as_str())
                .map(|s| polyline_distance(&s.points, (r.end.x, r.end.y)))
        })
        .collect();
    deviations.sort_by(f64::total_cmp);
    stats.median_deviation_m = deviations.get(deviations.len() / 2).copied().unwrap_or(0.0);
    for piece in pieces {
        stats.max_grade = stats.max_grade.max(piece.grade);
        stats.largest_miss_m = stats.largest_miss_m.max(piece.miss_m);
        if piece.state == DriveState::NotDrivable {
            stats.not_drivable_m +=
                (piece.end.0 - piece.start.0).hypot(piece.end.1 - piece.start.1);
        }
    }
    stats.paths_too_steep_m = steep_paths.iter().map(|s| s.length_m).sum();
    stats
}

/// The ground decision and the warnings about it.
fn decide_ground(
    project: &Project,
    sources: &LoadedSources,
    heightmap: &Heightmap,
    progress: &dyn Fn(&str),
) -> Result<(SurfaceGrid, Vec<String>), BuildError> {
    progress("Deciding the ground");
    let decided = build_surfaces(project, heightmap, &sources.as_sources())?;
    let mut warnings = Vec::new();
    if sources.land_cover.is_some() && decided.uncovered_share > UNCOVERED_WARN_SHARE {
        warnings.push(format!(
            "{:.0} % of the map is not covered by the land cover files; the slope and altitude rules decide the \
             ground there",
            decided.uncovered_share * 100.0
        ));
    }
    if let Some(osm) = sources.osm.as_ref().filter(|o| o.skipped_rings > 0) {
        warnings.push(format!(
            "{} OpenStreetMap ring(s) were skipped because the extract cuts them or lacks nodes; the land cover \
             or the rules decide there",
            osm.skipped_rings
        ));
    }
    Ok((decided.grid, warnings))
}

/// Generates the terrain, the roads and the ground of the project in `project_dir`, with the stages of this release
/// ([`Stages::DEFAULT`]).
///
/// `progress` is called with a short line before every step.
///
/// # Errors
/// Any [`BuildError`]; every source is read before anything is decided, so a bad file costs nothing.
pub fn generate(
    project_dir: &Path,
    project: &Project,
    tools: &Tools,
    progress: &dyn Fn(&str),
) -> Result<Generated, BuildError> {
    generate_with(project_dir, project, tools, Stages::DEFAULT, progress)
}

/// [`generate`] with the stages switched on or off. The lots are read from the same OpenStreetMap extracts the
/// ground is decided from ([`naves_core::lot::areas`]) and only when their stage is on.
///
/// # Errors
/// As [`generate`].
pub fn generate_with(
    project_dir: &Path,
    project: &Project,
    tools: &Tools,
    stages: Stages,
    progress: &dyn Fn(&str),
) -> Result<Generated, BuildError> {
    generate_from(project_dir, project, tools, stages, None, progress)
}

/// [`generate_with`] with the source layer already read: with `Some(source)` the extract and the edits are not read
/// again (the editor has them), with `None` they are read from `project_dir`. This is the one pipeline.
///
/// # Errors
/// As [`generate`].
#[expect(
    clippy::too_many_lines,
    reason = "the pipeline is one list of steps, in the order they run, and each is a few lines"
)]
pub fn generate_from(
    project_dir: &Path,
    project: &Project,
    tools: &Tools,
    stages: Stages,
    source: Option<Source>,
    progress: &dyn Fn(&str),
) -> Result<Generated, BuildError> {
    if project.sources.dem.is_empty() {
        return Err(BuildError::NoDem);
    }
    // the stage reads the tree cover only after the roads and the terrain: a file that is gone is found now
    if stages.vegetation {
        TreeCover::check_readable(project_dir, &project.sources.tree_cover)?;
    }
    progress("Reading the elevation data");
    let dem_files: Vec<PathBuf> = project
        .sources
        .dem
        .iter()
        .map(|p| project_dir.join(p))
        .collect();
    let dem = Dem::open(&dem_files)?;
    progress("Sampling the heightmap");
    let dem_map = build_heightmap(project, &dem)?;
    // the project's OSM copy is loaded once for the surfaces, the place names and the roads
    if !project.sources.osm.is_empty() {
        progress("Reading the OpenStreetMap data");
    }
    let copy = project_copy(project_dir, project)?;
    let osm_data = copy.as_ref().map(|(data, _)| Arc::clone(data));
    let sources = LoadedSources::open_with(project, project_dir, progress, osm_data.as_deref())?;
    let frame = MapGeo::new(project).map_err(HeightmapError::from)?;
    let place_names = osm_data.as_deref().map_or_else(Vec::new, |data| {
        place_names(data, &frame, project.map_size_m())
    });
    let mut read = read_features(
        project,
        project_dir,
        &frame,
        source,
        osm_data.as_deref(),
        progress,
    )?;
    // `edits/objects.toml` is where an edit of a generated object lives now; `edits/overrides.toml` is the old file,
    // still read for a project that was not migrated, and what `objects.toml` has wins
    let old_overrides = Overrides::load(project_dir)?;
    let (mut overrides, unprojected) = read.objects.to_overrides(&frame);
    let new_ids: BTreeSet<&ObjectId> = read.objects.objects.iter().map(|e| &e.object).collect();
    overrides.edits = old_overrides
        .edits
        .into_iter()
        .filter(|edit| !new_ids.contains(&edit.id))
        .chain(overrides.edits)
        .collect();
    let lakes = sources
        .osm
        .as_ref()
        .map_or(&[][..], |o| o.polygons.as_slice());
    // the lot areas of the same extracts, with the hand-made lot edits applied (a custom map without OpenStreetMap
    // has the drawn lots alone), in map metres and with stable ids
    let (lots, skipped_lots) = if stages.lots {
        let before = sources
            .osm
            .as_ref()
            .map_or_else(Vec::new, |land| land.lots.clone());
        let (edited, lot_report) = apply_lot_edits(&before, &read.extract, &read.way_edits);
        read.edits.absorb_lots(lot_report, &before);
        let land = OsmLand {
            lots: edited,
            ..OsmLand::default()
        };
        naves_core::lot::areas(&land, &frame)
    } else {
        (Vec::new(), 0)
    };
    // rings the reader of the extract could not close or that have no three corners, beside those `lot::areas`
    // skips for a point that cannot be projected
    let skipped_lot_rings = if stages.lots {
        sources
            .osm
            .as_ref()
            .map_or(0, |land| land.skipped_lot_rings)
    } else {
        0
    };
    // the ground edits come before the roads, which are fitted on that ground and do not change those shapes
    let way_exists = |id: ElementId| id.raw().is_some_and(|raw| read.way_ids.contains(&raw));
    let mut base = dem_map.clone();
    let (mut terrain, held) = apply_terrain_edits(
        &mut base,
        &dem_map,
        &read.terrain,
        Stage::Ground,
        &frame,
        &project.scale,
        &way_exists,
    );
    let mut roads = place_roads(
        &read,
        &lots,
        lakes,
        &base,
        &held,
        &frame,
        tools,
        stages,
        project.roads.height_solve,
        progress,
    )?;
    let mut heightmap = roads
        .conformed
        .as_ref()
        .map_or_else(|| base.clone(), |c| c.heightmap.clone());
    // the finish edits shape the finished terrain; the objects and the surfaces are made on it
    let (finish, _) = apply_terrain_edits(
        &mut heightmap,
        &dem_map,
        &read.terrain,
        Stage::Finish,
        &frame,
        &project.scale,
        &way_exists,
    );
    terrain.merge(finish);
    let features = read.features;
    let (edits, edits_outside) = (read.edits, read.outside);
    let ground_edits = read.ground;

    let decks = deck_levels(&roads);
    let spans = built_spans(&roads.net, &decks, &heightmap, roads.catalog.as_ref());
    // the entries of edits/objects.toml, resolved before the ground is fitted to them: which models are on the map and
    // which span each bridge replacement takes (the spans are made from the terrain before the fit, as before)
    let resolved = resolve_object_edits(&spans, &read.objects, &frame, project.map_size_m());
    // the earthwork the build makes for them — a pad under a placed road part and at the ports of a replaced bridge —
    // after the finish edits and before anything stands on that ground (spec 5.4); it is made here, never stored, so
    // it is not part of the user's terrain report
    let fits = fit_shapes(
        &resolved.models,
        &resolved.bridges,
        roads.catalog.as_ref(),
        &frame,
        &heightmap,
        &project.scale,
    );
    // the fit pads are the build's own earthwork, not the user's edits: what they come to is not part of the terrain
    // report
    let (_fit_report, _held) = apply_terrain_edits(
        &mut heightmap,
        &dem_map,
        &fits,
        Stage::Finish,
        &frame,
        &project.scale,
        &way_exists,
    );
    let mut generated = road_objects(&roads.net);
    // how far the user's bridge replacements stand above their spans' decks, in game metres, by span
    let raised: BTreeMap<String, f64> = resolved
        .bridges
        .iter()
        .map(|(_, entry, span)| (span.id.clone(), entry.offset_m * project.scale.height))
        .collect();
    let placed_edits = apply_object_edits(
        &mut generated,
        resolved,
        &heightmap,
        project.scale.height,
        roads.catalog.as_ref(),
    );
    // the edits of poles go to the power stage, which matches them by id; with the stage off there is no pole to
    // take one, and no other stage may: they wait in their file
    let (power_edits, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut overrides.edits)
        .into_iter()
        .partition(|edit: &PinnedEdit| edit.id.preset == POWER_PRESET);
    overrides.edits = rest;
    // the edits of trees go to the vegetation stage, which follows them by place (design 9.3); with the stage off
    // nothing changes
    let tree_edits: Vec<PinnedEdit> = if stages.vegetation {
        let (trees, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut overrides.edits)
            .into_iter()
            .partition(|edit| edit.id.preset == naves_core::vegetation::TREE_PRESET);
        overrides.edits = rest;
        trees
    } else {
        Vec::new()
    };
    let (placed, mut orphans, applied) = apply_overrides(&generated, &overrides);
    // what the build applied of these objects: the edits of the old `edits/overrides.toml` are not objects.toml entries
    let mut edited = applied.iter().filter(|id| new_ids.contains(id)).count();
    let mut objects = sorted(placed);
    let mut heights = object_heights(
        &objects,
        &heightmap,
        &decks,
        roads.catalog.as_ref(),
        &generated,
    );
    // what the user placed or replaced, of all objects: what the wires are reported over
    let users: Vec<PlacedObject> = if stages.power {
        let replaced: BTreeMap<&ObjectId, &str> = overrides
            .edits
            .iter()
            .filter_map(|edit| match &edit.edit {
                Override::Replaced { model } => Some((&edit.id, model.as_str())),
                _ => None,
            })
            .collect();
        objects
            .iter()
            .filter(|o| {
                o.id.as_ref()
                    .is_some_and(|id| replaced.get(id) == Some(&o.model.as_str()))
            })
            .chain(&placed_edits.objects)
            .cloned()
            .collect()
    } else {
        Vec::new()
    };
    // the placed models come after the generated objects, the replaced bridges after them
    objects.extend(placed_edits.objects);
    heights.extend(placed_edits.heights);
    // the pipes of the culverts come last, each scaled and at the height of its bottom
    // the road as built is what the pipes lie under: the finished terrain under it
    let road_at = |p: (f64, f64)| f64::from(heightmap.sample(p.0, p.1).height);
    for pipe in pipe_objects(&roads.net.bridge_fits, &road_at) {
        objects.push(pipe.object);
        heights.push(narrow(pipe.height));
    }
    // the ground is painted below: the decided ground, then the lots (largest first), then the paths (a street that
    // lies in painted lots is not painted), then the road beds. The classes are the ones `paint_lots` is given: exactly
    // the lots with a decision.
    let classes = roads.net.lots.as_ref().map_or_else(Vec::new, lot_classes);
    let painted: Vec<LotArea> = lots
        .iter()
        .filter(|area| classes.iter().any(|(id, _)| *id == area.id))
        .cloned()
        .collect();
    // the map as built (what the build placed and what OpenStreetMap adds), for the power lines and the vegetation.
    // Of the objects as they end up in the world (the user's models and replaced bridges, the road pieces the user
    // moved or replaced, the orphaned edits that became objects of their own, the pipes) and of the decks, outlines;
    // the poles are not among them, the power stage adds what is kept free around each
    let mut around = (stages.vegetation || stages.power).then(|| {
        let placed_outlines = footprints(&objects, &[], roads.catalog.as_ref());
        let deck_outlines = footprints(&[], &spans, roads.catalog.as_ref());
        let mut around =
            road_surroundings(&roads.graph, &roads.net, &features, roads.catalog.as_ref());
        around.merge(area_surroundings(
            &painted,
            &deck_outlines,
            &placed_outlines,
        ));
        if let Some(data) = osm_data.as_deref() {
            let none = OsmLand::default();
            around.merge(osm_surroundings(
                data,
                sources.osm.as_ref().unwrap_or(&none),
                &frame,
                &project.scale,
                true,
            ));
        }
        around
    });
    // the power lines: poles on the finished terrain, then the strips of their lines as built
    let power = if let Some(around) = around.as_mut().filter(|_| stages.power) {
        progress("Placing the power lines");
        let none = OsmData::default();
        let built = power::build(&PowerInput {
            osm: osm_data.as_deref().unwrap_or(&none),
            frame: &frame,
            ground: PoleGround {
                surroundings: around,
                heightmap: &heightmap,
                map_size_m: frame.map_size_m(),
                scale_h: project.scale.horizontal,
            },
            placed: &area_surroundings(&[], &[], &footprints(&users, &[], roads.catalog.as_ref())),
            decks: &deck_surfaces(&spans, roads.catalog.as_ref(), &raised),
            edits: &power_edits,
        });
        // once: a second call would add every shape again
        power_surroundings(around, &built.net);
        let used: BTreeSet<String> = built
            .net
            .poles
            .iter()
            .filter_map(|pole| pole_model(&pole.model))
            .map(|model| model.path.to_string())
            .collect();
        check_power_models(&tools.dayz_server, &used)?;
        let mut poles: Vec<&Pole> = built.net.poles.iter().collect();
        poles.sort_by(|a, b| a.id.cmp(&b.id));
        for pole in poles {
            objects.push(PlacedObject {
                id: Some(pole.id.clone()),
                model: pole.model.clone(),
                x: pole.at.0,
                y: pole.at.1,
                yaw: pole.yaw,
                scale: 1.0,
            });
            heights.push(pole_height(pole, &heightmap));
        }
        orphans.extend(built.edited.orphans.iter().cloned());
        edited += built
            .edited
            .applied
            .iter()
            .filter(|id| new_ids.contains(id))
            .count();
        Some(built)
    } else {
        None
    };

    let (mut surfaces, mut warnings) = decide_ground(project, &sources, &heightmap, progress)?;
    if !unprojected.is_empty() {
        warnings.push(format!(
            "{} edit(s) in edits/objects.toml cannot be placed on the map: their position cannot be projected; they \
             are kept in the file and are not applied",
            unprojected.len()
        ));
    }
    if !stages.power && !power_edits.is_empty() {
        warnings.push(format!(
            "{} edit(s) of power poles wait until power lines are built",
            power_edits.len()
        ));
    }
    let skipped = skipped_lots + skipped_lot_rings;
    if skipped > 0 {
        warnings.push(format!(
            "{skipped} OpenStreetMap lot ring(s) were skipped: the extract cuts them, they lack nodes, have fewer \
             than three corners or a point that cannot be projected; they get no surface"
        ));
    }
    // the vegetation stage: the ground under the trees, before the lots, the paths, the user's ground edits and the
    // road beds are painted over it
    let planted = if let Some(around) = around.filter(|_| stages.vegetation) {
        warnings.extend(map_warnings(project, &heightmap));
        progress("Deciding where the forest grows");
        // the user's ground edits on a copy (their report comes from the real application below): the forest stays off
        // what the user painted to a class that is no forest
        let mut edited = surfaces.clone();
        let _ = apply_ground_edits(
            &mut edited,
            &ground_edits,
            &frame,
            &project.scale,
            project.ground.edge_m,
        );
        let ground = ground_for_vegetation(
            &GroundInput {
                edited: &edited,
                project,
                project_dir,
                sources: &sources.as_sources(),
                base: &base,
                heightmap: &heightmap,
                surroundings: &around,
                lots: &painted,
            },
            &mut surfaces,
        )?;
        if project.sources.tree_cover.is_empty() && ground.forest.has_forest() {
            progress(
                "No tree cover file is listed: the forest density is random (`naves treecover fetch` gets the data)",
            );
        }
        Some((around, ground))
    } else {
        None
    };
    paint_lots(&mut surfaces, &lots, &classes);
    paint_paths_with(&mut surfaces, &features, &painted);
    // the user's ground edits, after the lots and the paths (which do not win over what the user decided) and
    // before the road beds (which the placement decided and which are what the pieces stand on)
    let ground = apply_ground_edits(
        &mut surfaces,
        &ground_edits,
        &frame,
        &project.scale,
        project.ground.edge_m,
    );
    if !ground.off_map.is_empty() {
        warnings.push(format!(
            "{} ground edit(s) in edits/ground.toml cover no cell of this map; they are kept in the file and \
             apply again when the map covers them",
            ground.off_map.len()
        ));
    }
    if !ground.unprojected.is_empty() {
        warnings.push(format!(
            "{} ground edit(s) in edits/ground.toml cannot be placed: a position cannot be projected; they are \
             kept in the file and are not applied",
            ground.unprojected.len()
        ));
    }
    paint_roads(
        &mut surfaces,
        &roads.graph,
        &roads.net,
        roads.catalog.as_ref(),
    );
    let planted = match planted {
        Some((around, ground)) => {
            progress("Planting the vegetation");
            let built = vegetation(&VegetationParams {
                project,
                project_dir,
                tools,
                osm: osm_data.as_deref(),
                frame: &frame,
                ground: &ground,
                surfaces: &surfaces,
                surroundings: &around,
                heightmap: &heightmap,
                edits: &tree_edits,
            })?;
            // the edits that found no tree are reported like those of the road objects
            orphans.extend(built.orphans.iter().cloned());
            // and the edits that took a tree count as applied
            edited += built
                .applied
                .iter()
                .filter(|id| new_ids.contains(id))
                .count();
            Some(built)
        }
        None => None,
    };

    progress("Checking the roads");
    let pieces = check_roads_on_terrain(
        &roads.net,
        &heightmap,
        &base,
        &side_slopes(&roads.net, &base),
    );
    let steep_paths = check_walkable(&features, &heightmap);
    let empty = Conformed {
        heightmap: heightmap.clone(),
        max_cut_m: 0.0,
        max_fill_m: 0.0,
        conflicts: Vec::new(),
        capped: Vec::new(),
        buried: Vec::new(),
        floating: Vec::new(),
    };
    let water = sources
        .osm
        .as_ref()
        .map_or(&[][..], |o| o.polygons.as_slice());
    let mut violations = check_roads(
        &roads.net,
        &roads.profiles,
        &roads.junctions,
        roads.conformed.as_ref().unwrap_or(&empty),
        &pieces,
        &steep_paths,
        &orphans,
        water,
        &frame,
        &roads.dips,
    );
    if let Some(report) = roads.net.lots.as_ref() {
        violations.extend(lot_violations(report, &roads.net.clean));
        sort_violations(&mut violations);
    }
    // the grid height solve reports what its rules had to give way on itself; the per-joint solve reports through the
    // shaping above
    if !roads.grid_findings.is_empty() {
        violations.append(&mut roads.grid_findings);
        sort_violations(&mut violations);
    }
    if let Some(built) = planted.as_ref().filter(|b| !b.violations.is_empty()) {
        violations.extend(built.violations.iter().cloned());
        sort_violations(&mut violations);
    }
    if let Some(built) = power.as_ref().filter(|b| !b.violations.is_empty()) {
        violations.extend(built.violations.iter().cloned());
        sort_violations(&mut violations);
    }
    let found = edit_violations(&edits, &edits_outside, &terrain, &frame);
    if !found.is_empty() {
        violations.extend(found);
        sort_violations(&mut violations);
    }
    let objects_found = object_violations(
        &placed_edits.models_outside,
        &placed_edits.bridges_outside,
        &placed_edits.broken,
        &frame,
    );
    if !objects_found.is_empty() {
        violations.extend(objects_found);
        sort_violations(&mut violations);
    }
    let osm = match copy.as_ref() {
        Some((data, manifest)) => {
            Some(summarize(data, manifest, &frame).map_err(HeightmapError::from)?)
        }
        None => None,
    };
    if let Some(catalog) = roads.catalog.as_ref() {
        warnings.extend(catalog.warnings().iter().cloned());
    }
    warnings.extend(roads.net.warnings.iter().cloned());
    if let Some(built) = planted.as_ref() {
        warnings.extend(built.warnings.iter().cloned());
    }
    if let Some(skipped) = power
        .as_ref()
        .map(|b| b.report.high_lines_skipped)
        .filter(|&n| n > 0)
    {
        warnings.push(format!("{skipped} high-voltage line(s) are not built yet"));
    }
    let stats = statistics(&roads, &pieces, &steep_paths);
    // the entries that were kept in the file and not built, by id, models and replacements together
    let mut outside: Vec<u64> = placed_edits
        .models_outside
        .iter()
        .chain(&placed_edits.bridges_outside)
        .map(|(id, _)| *id)
        .collect();
    outside.sort_unstable();
    let mut broken: Vec<u64> = placed_edits.broken.iter().map(|(id, _)| *id).collect();
    broken.sort_unstable();
    let objects_report = ObjectsReport {
        placed: placed_edits.placed,
        replaced_bridges: placed_edits.replaced_bridges,
        edited,
        outside,
        broken,
    };
    let footprints = footprints(&objects, &spans, roads.catalog.as_ref());
    let used_tree_cover = planted
        .as_ref()
        .map_or_else(Vec::new, |_| project.sources.tree_cover.clone());
    let (vegetation, vegetation_heights, vegetation_tilts, vegetation_report) = match planted {
        Some(built) => (
            built.objects,
            built.heights,
            built.tilts,
            Some(built.report),
        ),
        None => (Vec::new(), Vec::new(), Vec::new(), None),
    };
    let (wires, power_report) = match power {
        Some(built) => (built.wires, Some(built.report)),
        None => (Vec::new(), None),
    };
    Ok(Generated {
        dem: dem_map,
        base,
        heightmap,
        surfaces,
        objects,
        heights,
        footprints,
        features,
        pieces,
        violations,
        stats,
        warnings,
        used_land_cover: sources.land_cover.is_some(),
        used_osm: sources.osm.is_some(),
        used_tree_cover,
        place_names,
        osm,
        bridges: roads.net.bridge_fits.clone(),
        spans,
        objects_report,
        edits,
        terrain,
        ground,
        edits_outside,
        smooth: roads.net.smooth.clone(),
        reroute: roads.net.reroute.clone(),
        lots: roads.net.lots.clone(),
        clean: roads.net.clean.clone(),
        vegetation,
        vegetation_heights,
        vegetation_tilts,
        vegetation_report,
        wires,
        power_report,
    })
}

/// The decks the wires have to keep clear of: the outline of every span, as high as its higher port, plus what a
/// replacement of that bridge stands above it (`raised`, game metres, by span).
fn deck_surfaces(
    spans: &[BuiltSpan],
    catalog: Option<&PieceCatalog>,
    raised: &BTreeMap<String, f64>,
) -> Vec<DeckSurface> {
    footprints(&[], spans, catalog)
        .into_iter()
        .zip(spans)
        .map(|(outline, span)| DeckSurface {
            outline,
            height_m: span.port_decks[0].max(span.port_decks[1])
                + raised.get(&span.id).copied().unwrap_or_default(),
        })
        .collect()
}

/// The height at which a pole stands: the middle of its model over its foot. A model the user put in its place has
/// no measured height and stands on the terrain, like any replaced object.
fn pole_height(pole: &Pole, heightmap: &Heightmap) -> f32 {
    pole_model(&pole.model).map_or_else(
        || heightmap.sample(pole.at.0, pole.at.1).height,
        |model| narrow(pole.foot_m + model.half_height_m),
    )
}

/// Half the side of the square that stands for an object the catalog has no outline of, in map metres.
const UNKNOWN_HALF_M: f64 = 1.0;

/// The outline of every object in map metres, in the order of `objects`, then the deck of every span: the catalog's
/// outline of the model turned to the object's yaw and scaled, or a small square where the catalog does not know
/// the model.
fn footprints(
    objects: &[PlacedObject],
    spans: &[BuiltSpan],
    catalog: Option<&PieceCatalog>,
) -> Vec<Vec<(f64, f64)>> {
    let square = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
        .map(|(x, y)| (x * UNKNOWN_HALF_M, y * UNKNOWN_HALF_M));
    let outlines = objects.iter().map(|object| {
        let Some(outline) = catalog.and_then(|c| c.footprint(&object.model)) else {
            return square
                .iter()
                .map(|(x, y)| (object.x + x, object.y + y))
                .collect();
        };
        // the turn of the editor's outline of a selected object (`gui::edit::place::outline_of`)
        let (sin, cos) = object.yaw.sin_cos();
        let unit = object.scale;
        outline
            .iter()
            .map(|&(x, y)| {
                (
                    object.x + unit * (x * sin + y * cos),
                    object.y + unit * (x * cos - y * sin),
                )
            })
            .collect()
    });
    let decks = spans.iter().map(|span| {
        let half = span.width / 2.0;
        let (sin, cos) = span.heading.sin_cos();
        // across the deck, to the left of where the road runs
        let across = (cos * half, -sin * half);
        let [from, to] = span.ports;
        vec![
            (from.0 - across.0, from.1 - across.1),
            (to.0 - across.0, to.1 - across.1),
            (to.0 + across.0, to.1 + across.1),
            (from.0 + across.0, from.1 + across.1),
        ]
    });
    outlines.chain(decks).collect()
}

/// The strips as given to `conform`: a strip whose every segment lies on stretches tagged `naves:earthwork=no` is
/// left without joints, so the ground is not shaped to it (it keeps its place in the list: the bridges refer to
/// strips by index). The road still has its pieces and heights; `road_misses_terrain` reports where it misses the
/// ground. A strip that also runs on a stretch with earthwork keeps its earthwork as a whole.
fn earthwork_strips(
    strips: &[RoadStrip],
    net: &PlacedNetwork,
    graph: &RoadGraph,
) -> Vec<RoadStrip> {
    let off: BTreeSet<&str> = graph
        .stretches
        .iter()
        .filter(|s| !s.earthwork)
        .map(|s| s.id.as_str())
        .collect();
    if off.is_empty() {
        return strips.to_vec();
    }
    let no_earthwork = |strip: &RoadStrip| {
        !strip.slots.is_empty()
            && strip.slots.iter().all(|&slot| {
                net.roads.get(slot).is_some_and(|road| {
                    naves_core::roadnet::slot_stretch_ids(&road.slot.stretch)
                        .all(|id| off.contains(id))
                })
            })
    };
    strips
        .iter()
        .map(|strip| {
            if no_earthwork(strip) {
                RoadStrip {
                    joints: Vec::new(),
                    ..strip.clone()
                }
            } else {
                strip.clone()
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn way(
        id: i64,
        family: naves_core::catalog::Family,
        oneway: naves_core::features::Oneway,
        roundabout: bool,
    ) -> Feature {
        Feature {
            id: format!("osm/way/{id}/0"),
            way_id: id,
            source: naves_core::features::Source::Osm,
            kind: naves_core::features::FeatureKind::Road {
                family,
                drivable: true,
                bridge: false,
                tunnel: false,
                roundabout,
                layer: 0,
                use_sidepath: false,
                oneway,
                paving: None,
                held: false,
                plan: false,
                earthwork: true,
                link: false,
            },
            points: vec![(0.0, 0.0), (50.0, 0.0)],
            nodes: vec![id * 10, id * 10 + 1],
        }
    }

    #[test]
    fn a_deck_under_wires_is_as_high_as_its_higher_port() {
        let span = BuiltSpan {
            id: "1".to_string(),
            ways: vec![1],
            at: (15.0, 10.0),
            heading: std::f64::consts::FRAC_PI_2,
            length: 10.0,
            deck: 8.0,
            width: 4.0,
            ports: [(10.0, 10.0), (20.0, 10.0)],
            port_decks: [9.0, 7.0],
            objects: Vec::new(),
            kind: "x".to_string(),
        };
        let decks = deck_surfaces(std::slice::from_ref(&span), None, &BTreeMap::new());
        assert_eq!(decks.len(), 1);
        assert!((decks[0].height_m - 9.0).abs() < 1e-12);
        assert_eq!(decks[0].outline, footprints(&[], &[span], None)[0]);
    }

    #[test]
    fn missing_directions_are_told_from_roads_that_have_them_by_tag() {
        use naves_core::catalog::Family;
        use naves_core::features::Oneway;
        let missing = |features: &[Feature]| directions_missing(&build_graph(features));
        // a roundabout and a motorway are one-way without any tag: they say nothing about the copy
        assert!(missing(&[
            way(1, Family::Asf2, Oneway::No, false),
            way(2, Family::Asf2, Oneway::Forward, true),
            way(3, Family::Asf1, Oneway::Forward, false),
        ]));
        // a one-way street of another kind is from a copy with the tags
        assert!(!missing(&[
            way(1, Family::Asf2, Oneway::No, false),
            way(4, Family::Asf3, Oneway::Forward, false),
        ]));
        // nothing at all is nothing to say
        assert!(!missing(&[]));
    }

    fn object(model: &str, at: (f64, f64), yaw_deg: f64) -> PlacedObject {
        PlacedObject {
            id: None,
            model: model.to_string(),
            x: at.0,
            y: at.1,
            yaw: yaw_deg.to_radians(),
            scale: 1.0,
        }
    }

    fn near(a: (f64, f64), b: (f64, f64)) -> bool {
        (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9
    }

    #[test]
    fn an_object_the_catalog_does_not_know_is_a_small_square() {
        let outlines = footprints(&[object("x\\unknown.p3d", (100.0, 50.0), 0.0)], &[], None);
        let [square] = outlines.as_slice() else {
            panic!("{outlines:?}");
        };
        assert_eq!(square.len(), 4);
        for corner in square {
            assert!((corner.0 - 100.0).abs() <= 1.0 + 1e-9, "{square:?}");
            assert!((corner.1 - 50.0).abs() <= 1.0 + 1e-9, "{square:?}");
        }
    }

    #[test]
    fn a_known_object_is_its_catalog_outline_turned_to_its_yaw() {
        let catalog = naves_core::catalog::testing::synthetic_catalog();
        let model = catalog
            .pieces(naves_core::catalog::Family::Asf3)
            .first()
            .expect("the synthetic catalog has an asphalt piece")
            .model
            .clone();
        let outline = catalog.footprint(&model).expect("a piece has a footprint");
        let turned = footprints(&[object(&model, (10.0, 20.0), 90.0)], &[], Some(&catalog));
        let [got] = turned.as_slice() else {
            panic!("{turned:?}");
        };
        // the same turn as the editor's outline of a selected object (`place::outline_of`)
        for (&(x, y), &corner) in outline.iter().zip(got) {
            assert!(
                near(corner, (10.0 + x, 20.0 - y)),
                "{corner:?} from {x}, {y}"
            );
        }
    }

    #[test]
    fn a_span_is_its_deck() {
        let span = BuiltSpan {
            id: "1:1-2".into(),
            ways: vec![1],
            at: (50.0, 0.0),
            heading: std::f64::consts::FRAC_PI_2,
            length: 100.0,
            deck: 10.0,
            width: 8.0,
            ports: [(0.0, 0.0), (100.0, 0.0)],
            port_decks: [10.0, 10.0],
            objects: Vec::new(),
            kind: "bridge_wood2".into(),
        };
        let outlines = footprints(&[], &[span], None);
        let [deck] = outlines.as_slice() else {
            panic!("{outlines:?}");
        };
        let expected = [(0.0, 4.0), (100.0, 4.0), (100.0, -4.0), (0.0, -4.0)];
        assert_eq!(deck.len(), 4);
        for corner in expected {
            assert!(deck.iter().any(|c| near(*c, corner)), "{deck:?}");
        }
    }

    fn plain_stretch(id: &str, earthwork: bool) -> naves_core::roadnet::Stretch {
        naves_core::roadnet::Stretch {
            id: id.to_string(),
            family: naves_core::catalog::Family::Asf3,
            drivable: true,
            bridge: false,
            tunnel: false,
            roundabout: false,
            layer: 0,
            points: Vec::new(),
            start: 1,
            end: 2,
            bridge_kind: None,
            bridge_offset: 0.0,
            use_sidepath: false,
            oneway: naves_core::features::Oneway::No,
            paved_m: 0.0,
            unpaved_m: 0.0,
            held: false,
            plan: false,
            earthwork,
            link: false,
            ways: Vec::new(),
        }
    }

    fn placed(stretch: &str) -> naves_core::roadplace::PlacedRoad {
        naves_core::roadplace::PlacedRoad {
            slot: naves_core::roadplace::Slot {
                stretch: stretch.to_string(),
                index: 0,
            },
            kind: PlacedKind::Piece,
            family: naves_core::catalog::Family::Asf3,
            drivable: true,
            model: String::new(),
            origin: naves_core::roadfit::Pose {
                x: 0.0,
                y: 0.0,
                heading: 0.0,
            },
            start: naves_core::roadfit::Pose {
                x: 0.0,
                y: 0.0,
                heading: 0.0,
            },
            end: naves_core::roadfit::Pose {
                x: 0.0,
                y: 0.0,
                heading: 0.0,
            },
            width: 7.0,
            scale: 1.0,
            abreast: 1,
        }
    }

    fn strip_on(slot: usize) -> RoadStrip {
        RoadStrip {
            slots: vec![slot],
            joints: vec![(0.0, 0.0, 1.0), (10.0, 0.0, 1.0)],
            bridge: Vec::new(),
            junction: Vec::new(),
            side_slope: Vec::new(),
            half_width: 3.5,
            rank: 3,
        }
    }

    #[test]
    fn a_strip_of_an_earthwork_free_stretch_is_not_given_to_conform() {
        let graph = RoadGraph {
            stretches: vec![plain_stretch("1:1-2", false), plain_stretch("2:2-3", true)],
            crossings: Vec::new(),
        };
        let net = PlacedNetwork {
            roads: vec![placed("1:1-2"), placed("2:2-3"), placed("1:1-2|2:2-3")],
            ..PlacedNetwork::default()
        };
        let strips = [strip_on(0), strip_on(1), strip_on(2)];
        let given = earthwork_strips(&strips, &net, &graph);
        assert_eq!(given.len(), 3);
        assert_eq!(given[0].joints, Vec::new());
        assert_eq!(given[1], strips[1]);
        // a junction of an earthwork road and an earthwork-free one keeps its earthwork
        assert_eq!(given[2], strips[2]);
    }

    #[test]
    fn the_lot_time_is_the_span_less_the_clean_up() {
        // no clean-up (a project without roads): the whole span
        assert_eq!(
            lot_time(Duration::from_millis(100), None),
            Duration::from_millis(100)
        );
        // the clean-up runs inside the span and is taken out
        assert_eq!(
            lot_time(Duration::from_millis(100), Some(Duration::from_millis(40))),
            Duration::from_millis(60)
        );
        // a clock that ticked backwards, or a clean-up that cannot be inside the span, gives zero, never a negative
        assert_eq!(
            lot_time(Duration::from_millis(10), Some(Duration::from_millis(40))),
            Duration::ZERO
        );
    }
}
