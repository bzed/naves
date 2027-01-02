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
    BridgeFit, BridgeLine, BridgeWater, choose, crossing_thickness, deck_thickness,
    fit_bridges_with_rails, fit_spanning_bridges,
};
use naves_core::buildings::network::{
    ChangedRoad, RoadChanges, apply, changed_roads, cut_at_walls, cut_driveways, grey_roads,
    in_colours, one_piece,
};
use naves_core::buildings::{BUILDING_PRESET, BUILDINGS_ENABLED, BuildingPlan, groups, read_sites};
use naves_core::catalog::{
    BridgeModel, Family, GREY_PIECE_WARNING, GREY_PREFIX, NO_GREY_PIECE_WARNING, PARTS_PREFIX,
    PieceCatalog, SAKHAL_PARTS_PREFIX, model_key, same_model,
};
use naves_core::checks::{DriveState, PieceCheck, check_roads_on_terrain, check_walkable};
use naves_core::conform::{
    AreaPatch, Conformed, LevelPatch, buried_in_decks, conform_held, floating_posts,
};
use naves_core::corridor::{Cause, WaterClass};
use naves_core::crosses::{CROSS_PRESET, CROSSES_ENABLED, CrossBuilt, CrossReport, Models};
use naves_core::culvert::pipe_objects;
use naves_core::dem::Dem;
use naves_core::dips::{Dip, DipAction, decide, find_dips};
use naves_core::edits::objects::{BridgeReplacement, Earthwork, PlacedModel};
use naves_core::edits::{
    Attached, By, EditReport, ElementId, GroundEdits, GroundReport, Height, ObjectEdits, Shape,
    ShapeKind, Stage, TerrainEdits, TerrainReport, WayAction, WayEdits, apply_ground_edits,
    apply_lot_edits, apply_terrain_edits, apply_way_edits,
};
use naves_core::features::{
    Feature, FeatureKind, SMALL_STREETS_ENABLED, WaterLine, bridge_water_lines, rail_features,
    road_features_beside, small_streets, water_lines,
};
use naves_core::forestry::edits::{EditedForest, apply_forest_edits};
use naves_core::forestry::mapped::LeftOut;
use naves_core::forestry::models::forest_model;
use naves_core::forestry::{
    self, FOREST_OBJECTS_ENABLED, FOREST_PRESET, ForestryInput, ForestryReport,
};
use naves_core::gridsolve::{GridCrossing, GridInput, solve_grid, violations as grid_violations};
use naves_core::heightmap::{Heightmap, HeightmapError, MapGeo, build_heightmap};
use naves_core::junctions::{
    Junction, JunctionKind, Junctions, add_lot_entries, find_junctions, hold_levelled_crossings,
};
use naves_core::lot::{
    Assessed, LOTS_ENABLED, LotArea, LotReport, LotSurface, Paving, SurfaceSource, line_in_lots,
};
use naves_core::netclean::{self, CleanReport, CutAccess, surviving_entries};
use naves_core::objects::Leaning;
use naves_core::objects::{
    GeneratedObject, ObjectId, Override, Overrides, PinnedEdit, PlacedObject, apply_overrides,
    bridge_object_height, panel_object_height, road_object_id, road_objects,
};
use naves_core::osm::{
    LandPolygon, OsmLand, OsmRailNode, OsmWay, OsmWays, rail_nodes_from, rail_platforms_from,
    rail_ways_from, ways_from,
};
use naves_core::osmcopy::{project_copy, project_data};
use naves_core::osmkind::{PlaceName, place_names};
use naves_core::power::clearance::DeckSurface;
use naves_core::power::models::pole_model;
use naves_core::power::poles::{Pole, PoleGround};
use naves_core::power::wires::WirePiece;
use naves_core::power::{self, POWER_ENABLED, POWER_PRESET, PowerInput, PowerReport};
use naves_core::profile::{
    LevelTie, Profiles, RoadStrip, level_ties, solve_clearing, solve_clearing_water,
    split_rail_strips, turnout_ties, water_clearances,
};
use naves_core::project::{HeightSolve, Project, Scale, TreeCoverFile};
use naves_core::rail::{
    PITCH_PIECES, RAIL_BED_DOUBLE_M, RAIL_BED_SINGLE_M, RAIL_ENABLED, RailCrossing,
    classify_crossings, classify_crossings_of, pitch_of_grade,
};
use naves_core::railbed::{
    bed_strips_with_paths, claim_at, earthwork_volumes, large_earthwork, profile_height_at,
};
use naves_core::railwiden::{WidenCache, place_widened_rails_with};
use naves_core::reroute::{REROUTE_ENABLED, RerouteParams, RerouteReport, reroute_graph};
use naves_core::roadfit::FitRules;
use naves_core::roadfit::FitStore;
use naves_core::roadnet::{
    BridgeOverRoad, DroppedDuplicate, Levelled, RampDropped, RoadGraph, build_graph,
    collapse_small_rings, crossings_under, drop_duplicates, drop_levelled_ramps, join_rails,
    level_low_crossings, open_underpasses, over_crossings, split_rails, stretch_ways,
};
use naves_core::roadplace::{
    PlacedKind, PlacedNetwork, PlacedRoad, RailLevel, Underpass, longest_bridge,
    place_network_over, rail_chains, rail_levels,
};
use naves_core::rocks::{
    EditedRocks, NaturalGrass, ROCK_PRESET, ROCKS_ENABLED, RockReport, big_rock_shapes,
    under_replaced_stones,
};
use naves_core::sideslope::side_slopes;
use naves_core::smooth::{
    SMOOTH_ENABLED, SmoothParams, SmoothReport, WaterTest, min_radius, smooth_graph_in_water,
};
use naves_core::stop::Stop;
use naves_core::surface::{LoadedSources, SurfaceClass, SurfaceGrid, build_surfaces};
use naves_core::surround::{KeepKind, Surroundings, paths_as_built};
use naves_core::surround::{
    area_surroundings, osm_surroundings, power_surroundings, rail_bed_surroundings, rail_lines,
    road_surroundings, water_surroundings,
};
use naves_core::validate::{
    Rule, Violation, check_roads, culvert_violations, drop_piped, edit_violations, lot_violations,
    object_violations, rail_in_water_violations, rail_join_violations, rail_switch_violations,
    rail_tunnel_violations, sort_violations, unlaid_violations, water_test,
};
use naves_core::vegetation::belt::split_belt;
use naves_core::vegetation::floor::{FloorInput, conifer_shares};
use naves_core::vegetation::region::{map_warnings, tree_cover_warning};
use naves_core::vegetation::tags::project_tags;
use naves_core::vegetation::{TREE_PRESET, VEGETATION_ENABLED, VegetationReport};
use naves_core::water::WATER_CLEARANCE_M;
use naves_core::water::beds::{BedKind, DeepCut, Moved};
use naves_core::water::crossings::CrossingCounts;
use naves_core::water::network::{FlowNetwork, MovedReach, lines_as_built, moved_reaches};
use naves_core::water::spurs::{SpurMoves, Way};
use naves_core::water::wet::HiddenRun;
use naves_formats::osm::OsmData;
use serde::Serialize;

use crate::build::{BuildError, has_own_origin, preset_of};
use crate::building_stage::{self, BuildingStage};
use crate::catalog_read::{check_power_models, in_road_catalog_folder, road_catalog};
use crate::cross_stage::{CrossStage, installed, mapped, missing, needs_missing};
use crate::fitcache::FitCache;
use crate::osm_report::{OsmSummary, summarize};
use crate::rock_stage::{self, RockStage};
use crate::tools::Tools;
use crate::transform::{built_upright, placed_height, roll_of_bank};
use crate::tree_catalog::{plant_archive, plant_archives_of};
use crate::vegetation_stage::{
    GroundInput, Tilt, VegetationGround, VegetationParams, fills_with_backslashes,
    ground_for_vegetation, unreadable_tree_cover, vegetation,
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
    /// Length of path with a paved `surface` that is painted as paving because the ground under it is a settlement, in
    /// map metres.
    pub paved_path_m: f64,
    /// Length of path with a paved `surface` that is painted as earth because the ground under it is no settlement, in
    /// map metres.
    pub paved_path_earth_m: f64,
}

/// How many crossings of roads and rails the build found, in [`RailReport`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub struct RailCrossingCounts {
    /// Crossings at one height (tagged, or untagged within the level limit), inside junction pieces and with a block alike.
    pub level: usize,
    /// Of those, the ones that got a crossing block.
    pub level_blocks: usize,
    /// Crossings of a road over a rail or a rail over a road: grade separated.
    pub separated: usize,
}

/// What the rail stage came to, `rail` of `build/report.json`; only a build with the rail stage on has it.
#[derive(Debug, Clone, PartialEq, Default, Serialize)]
pub struct RailReport {
    /// Kilometres of line that carry track (including bridges), in map metres.
    pub track_km: f64,
    /// Kilometres of abandoned line that only has its trackbed (profile, bed and path), in map metres.
    pub trackbed_km: f64,
    /// How many pieces were placed: track pieces and bridge models.
    pub pieces: usize,
    /// Pieces for each kilometre of track.
    pub pieces_per_km: f64,
    /// The steepest grade of any track piece, as the solved profile has it.
    pub max_grade: f64,
    /// The largest change of grade from one track piece to the next.
    pub max_grade_change: f64,
    /// The earth cut under the beds, in cubic metres (the slopes beside the bed are not counted).
    pub cut_m3: f64,
    /// The earth filled under the beds, in cubic metres.
    pub fill_m3: f64,
    /// The crossings with roads.
    pub crossings: RailCrossingCounts,
    /// How many stretches got a chain of bridge models.
    pub bridges: usize,
    /// How many `Rail_Signals` stand beside the track.
    pub signals: usize,
    /// How many platforms were made (each has a start and a turned start).
    pub platforms: usize,
    /// How many stretches were fitted with each set: `standard` and `small`.
    pub sets: BTreeMap<String, usize>,
    /// The set of each stretch: `standard` or `small`, by stretch id.
    pub stretch_sets: BTreeMap<String, String>,
    /// How many tight curves were widened outward to the radius of the set's tightest arc before the fit.
    pub widened_curves: usize,
    /// How many tight curves could not be widened that far (their stretches are fitted as they are).
    pub widen_unreached: usize,
    /// The furthest a widened line lies from the line of OpenStreetMap, in metres.
    pub widen_max_move_m: f64,
    /// The runs closer to a road than [`naves_core::railclear::RAIL_ROAD_CLEARANCE_M`] on the lines of OpenStreetMap, before
    /// the move.
    pub clearance_before: Vec<ClearanceRun>,
    /// The runs that are still short after the move (each is a `road_rail_conflict` finding).
    pub clearance_after: Vec<ClearanceRun>,
    /// Every run of pieces of track on a road, with the cause the corridor step names for it where it does. Not written to
    /// `report.json`: a run with a cause is a `corridor_exception`, and this list is what keeps it countable (`road-analysis`).
    #[serde(skip)]
    pub on_road: Vec<OnRoadSite>,
    /// The rail stretches as they were placed: what a clearance run's own extent along its stretch is cut with
    /// ([`cut_clearance_run`]), so that `road-analysis` prints the same pieces the build tells. Not written to
    /// `report.json`: a clearance run there is one entry, as measured.
    #[serde(skip)]
    pub rails: naves_core::roadnet::Rails,
}

/// Puts the joint of each branch stretch at the branch end of its turnout (`ties`, [`naves_core::profile::turnout_ties`]: `road`
/// the stretch that carries the turnout, `rail` the branch) at the height of the turnout there: the height of the turnout's
/// strip at the foot of the branch end on it. The turnout is rigid, its pitch is the chord of its own two joints, so its branch
/// end stands where that chord does; the joint solve ties the two within its tolerance, the grid solve within a slack of the
/// ground, and a centimetre of either is a step at the rail top (R37). `flat` are the pieces the strips' slots count.
fn branch_starts_on_turnouts(strips: &mut [RoadStrip], flat: &[PlacedRoad], ties: &[LevelTie]) {
    let on = |strip: &RoadStrip, k: usize, stretch: &str| {
        strip
            .slots
            .get(k)
            .and_then(|slot| flat.get(*slot))
            .is_some_and(|piece| piece.slot.stretch == stretch)
    };
    for tie in ties {
        // the height of the turnout's strip at the foot of the branch end
        let mut best: Option<(f64, f64)> = None;
        for strip in strips.iter() {
            for (k, pair) in strip.joints.windows(2).enumerate() {
                let [a, b] = pair else { continue };
                if !on(strip, k, &tie.road) {
                    continue;
                }
                let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                let length2 = dx * dx + dy * dy;
                if length2 <= 1e-12 {
                    continue;
                }
                let t = (((tie.at.0 - a.0) * dx + (tie.at.1 - a.1) * dy) / length2).clamp(0.0, 1.0);
                let d = (a.0 + t * dx - tie.at.0).hypot(a.1 + t * dy - tie.at.1);
                if best.is_none_or(|(least, _)| d < least) {
                    best = Some((d, a.2 + t * (b.2 - a.2)));
                }
            }
        }
        let Some((_, height)) = best else { continue };
        // the branch's joint at the branch end
        let mut nearest: Option<(f64, usize, usize)> = None;
        for (i, strip) in strips.iter().enumerate() {
            for (j, joint) in strip.joints.iter().enumerate() {
                let touches = on(strip, j, &tie.rail)
                    || j.checked_sub(1).is_some_and(|k| on(strip, k, &tie.rail));
                let d = (joint.0 - tie.at.0).hypot(joint.1 - tie.at.1);
                if touches && d < BRANCH_END_REACH_M && nearest.is_none_or(|(least, ..)| d < least)
                {
                    nearest = Some((d, i, j));
                }
            }
        }
        if let Some((_, i, j)) = nearest
            && let Some(joint) = strips.get_mut(i).and_then(|s| s.joints.get_mut(j))
        {
            joint.2 = height;
        }
    }
}

/// Puts the end joint of a strip that is no bridge at the height of the end of a bridge in another strip within
/// [`BRIDGE_END_REACH_M`] (R57): the track after a bridge that could not continue its deck pose to pose starts a strip of its own a
/// few centimetres away, and the grid solve leaves that joint free, so the rail top would step there. The bridge stays.
///
/// This sets a joint after the solve (as [`branch_starts_on_turnouts`] does): the solve did not see it, so the grade of the piece
/// that ends there is not one the solve checked (open item of R35: the solve should hold the joint itself).
fn starts_on_bridge_ends(strips: &mut [RoadStrip]) {
    // the ends of each strip: its first and its last joint, and whether the segment there is a bridge
    let ends = |strip: &RoadStrip| -> Vec<(usize, bool)> {
        let last = strip.joints.len().saturating_sub(1);
        if last == 0 {
            return Vec::new();
        }
        let segments = strip.slots.len().min(last);
        vec![
            (0, strip.bridge.first().copied().unwrap_or(false)),
            (
                last,
                segments
                    .checked_sub(1)
                    .and_then(|k| strip.bridge.get(k))
                    .copied()
                    .unwrap_or(false),
            ),
        ]
    };
    let decks: Vec<(f64, f64, f64)> = strips
        .iter()
        .flat_map(|strip| {
            ends(strip)
                .into_iter()
                .filter(|(_, bridge)| *bridge)
                .filter_map(|(j, _)| strip.joints.get(j).copied())
        })
        .collect();
    if decks.is_empty() {
        return;
    }
    for strip in strips.iter_mut() {
        for (j, bridge) in ends(strip) {
            if bridge {
                continue;
            }
            let Some(joint) = strip.joints.get_mut(j) else {
                continue;
            };
            let nearest = decks
                .iter()
                .map(|d| ((d.0 - joint.0).hypot(d.1 - joint.1), d.2))
                .filter(|(gap, _)| *gap < BRIDGE_END_REACH_M)
                .min_by(|a, b| a.0.total_cmp(&b.0));
            if let Some((_, height)) = nearest {
                joint.2 = height;
            }
        }
    }
}

/// How far from the end of a bridge the end of the track before or after it may lie and still be put at the bridge's height, in
/// metres ([`starts_on_bridge_ends`]): a broken join at a bridge restarts at the foot of the bridge's end on the line, within
/// centimetres of it.
const BRIDGE_END_REACH_M: f64 = 0.5;

/// How far from the branch end of a turnout the first joint of its branch may lie, in metres ([`branch_starts_on_turnouts`]).
const BRANCH_END_REACH_M: f64 = 0.5;

impl RailTrack {
    /// The measures of the rail stage: `beds` are the rails' beds as the terrain was shaped to them
    /// ([`RailTrack::bed_strips`]) and `base` the ground before the shaping. Call it on the solved track, with its
    /// objects.
    fn report(&self, beds: &[RoadStrip], base: &Heightmap) -> RailReport {
        use naves_core::rail::SIGNAL_MODEL;
        let (cut_m3, fill_m3) = earthwork_volumes(beds, base);
        let (mut max_grade, mut max_grade_change) = (0.0_f64, 0.0_f64);
        for chain in &self.chains {
            let mut before: Option<f64> = None;
            for piece in chain {
                // the bed of an abandoned line (no model) keeps the limits of a road, not the track's
                if piece.model.is_empty() {
                    before = None;
                    continue;
                }
                let id = ObjectId {
                    feature: piece.slot.stretch.clone(),
                    preset: "rail".to_string(),
                    slot: piece.slot.index,
                };
                let Some(grade) = self
                    .levels
                    .get(&id)
                    .map(|l| l.grade)
                    .filter(|g| g.is_finite())
                else {
                    before = None;
                    continue;
                };
                max_grade = max_grade.max(grade.abs());
                if let Some(b) = before {
                    max_grade_change = max_grade_change.max((grade - b).abs());
                }
                before = Some(grade);
            }
        }
        let mut sets = BTreeMap::from([("standard".to_string(), 0), ("small".to_string(), 0)]);
        let mut stretch_sets = BTreeMap::new();
        for (stretch, small) in &self.sets {
            let name = if *small { "small" } else { "standard" };
            *sets.entry(name.to_string()).or_insert(0) += 1;
            stretch_sets.insert(stretch.clone(), name.to_string());
        }
        let count = |model: &str| {
            self.objects
                .iter()
                .filter(|o| o.model.contains(model))
                .count()
        };
        let track_km = self.track_m / 1000.0;
        RailReport {
            track_km,
            trackbed_km: self.trackbed_m / 1000.0,
            pieces: self.piece_count,
            pieces_per_km: if track_km > 0.0 {
                // a count of pieces: far below the range where f64 loses a unit
                #[expect(clippy::cast_precision_loss, reason = "a count of pieces")]
                let pieces = self.piece_count as f64;
                pieces / track_km
            } else {
                0.0
            },
            max_grade,
            max_grade_change,
            cut_m3,
            fill_m3,
            crossings: RailCrossingCounts {
                level: self.candidates.len(),
                level_blocks: self.sites.len(),
                separated: self.separations.len(),
            },
            bridges: self.bridge_count,
            signals: count(SIGNAL_MODEL),
            platforms: self.platforms_made,
            sets,
            stretch_sets,
            widened_curves: self.widened_curves,
            widen_unreached: self.widen_unreached,
            widen_max_move_m: self.widen_max_move_m,
            clearance_before: self.clearance_before.clone(),
            clearance_after: self.clearance.clone(),
            on_road: Vec::new(),
            rails: self.rails.clone(),
        }
    }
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

/// The crossings of a placed road network: see [`Generated::junctions`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct JunctionCounts {
    /// How many junction pieces were placed, by the file name of their model in lower case, without folder and
    /// extension.
    pub pieces: BTreeMap<String, usize>,
    /// Crossings without a junction piece where one road lies on top of the others.
    pub overlays: usize,
    /// Crossings without a junction piece where no road lies on top: all end there.
    pub joins: usize,
}

impl JunctionCounts {
    fn of(net: &PlacedNetwork) -> JunctionCounts {
        let mut pieces = BTreeMap::new();
        for road in net.roads.iter().filter(|r| r.kind == PlacedKind::Junction) {
            let file = road.model.rsplit(['\\', '/']).next().unwrap_or(&road.model);
            let file = file.to_ascii_lowercase();
            let name = file.strip_suffix(".p3d").unwrap_or(&file);
            *pieces.entry(name.to_string()).or_insert(0) += 1;
        }
        JunctionCounts {
            pieces,
            overlays: net.overlays.len(),
            joins: net.joins_without_junction.len(),
        }
    }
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
    /// How far each object is tilted nose up about the axis across its heading, in radians, in the order of `objects`:
    /// zero for everything but a model the user placed with a pitch, a water piece on a reach with a slope and a piece
    /// of track on a grade (that only while [`naves_core::rail::PITCH_PIECES`] is on, bridges always).
    pub pitches: Vec<f64>,
    /// How far each object is rolled, right side down, about the axis along its heading, in radians, in the order of
    /// `objects`: zero for everything but a model the user placed, a streambed on a steep slope, a small sheet that
    /// closes the outside of a bend of a river and a culvert pipe whose model lies across its heading.
    pub rolls: Vec<f64>,
    /// The bridge replacements among `objects`: the index of the model and the id of its entry in `edits/objects.toml`.
    /// The other objects without an id are the placed models.
    pub bridge_entries: Vec<(usize, u64)>,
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
    /// The roads that the rules of the buildings design changed; `None` with both the small streets and the buildings off.
    pub changed_roads: Option<Vec<ChangedRoad>>,
    /// The junction pieces of the placed roads and the crossings without one: what a change of the road widths is
    /// measured with (not part of `build/report.json`).
    pub junctions: JunctionCounts,
    /// How far the road pieces lie from the lines of their roads, and the parts of the lines without a road: for the
    /// same comparison (not part of `build/report.json`, and nothing is reported from it).
    pub line_fit: naves_core::roadline::LineFit,
    /// Things worth knowing about the ground and the roads that are not violations.
    pub warnings: Vec<String>,
    /// The land cover was used.
    pub used_land_cover: bool,
    /// OpenStreetMap was used.
    pub used_osm: bool,
    /// The tree cover files of the vegetation stage, for the credits: all the listed ones, whether a place used them
    /// or not, also when nothing is planted and one cannot be read. Empty when the stage is off.
    pub used_tree_cover: Vec<TreeCoverFile>,
    /// The named places of the project's OSM copy on the map, for the world config's `class Names`.
    pub place_names: Vec<PlaceName>,
    /// What the project's OSM copy holds of the map, and when it was imported; `None` without OpenStreetMap.
    pub osm: Option<OsmSummary>,
    /// What every OpenStreetMap bridge and every bridge over a river that Náves added ([`BridgeFit::added`]) was built
    /// from, and why, in the order of their stretches where bridges were added.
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
    /// What the rail stage came to; `None` when the stage is off or there is no railway to place.
    pub rail: Option<RailReport>,
    /// What the corridor step made of the graph; `None` when the stage is off or no two members are neighbours.
    pub corridor: Option<crate::corridor_stage::CorridorReport>,
    /// Counts of line fits `(asked, made, stored)` from the build's [`naves_core::roadfit::FitMemo`]: how many were
    /// asked for, how many of those were made, and how many the fits kept from earlier builds held.
    pub fit_memo: (u64, u64, u64),
    /// The trees, bushes and hedge plants of the vegetation stage: not part of `objects`, written to the world after
    /// every other object. Empty when the stage is off.
    pub vegetation: Vec<PlacedObject>,
    /// The forest objects, after their edits: not part of `objects`, written to the world like the plants, after
    /// `objects` and before `vegetation`. Their footprints follow those of the spans. Empty when the stage is off.
    pub forestry: Leaning,
    /// The numbers of the forest objects; `None` when the stage is off.
    pub forestry_report: Option<ForestryReport>,
    /// The big rocks, then the stones, after their edits: written to the world after `forestry`. Their footprints are
    /// not among `footprints`: they are shown only where the trees are. Empty when the stage is off.
    pub rocks: Leaning,
    /// The numbers of the rocks; `None` when the stage is off.
    pub rock_report: Option<RockReport>,
    /// The summit crosses, the wayside crosses and the shrines, after their edits: written to the world after
    /// `rocks`. Their footprints are not among `footprints`: they are shown only where the plants are. Empty when the
    /// stage is off.
    pub crosses: Leaning,
    /// The numbers of the crosses; `None` when the stage is off, when the map has no summit to put one on, or when
    /// the install has none of the stage's models.
    pub cross_report: Option<CrossReport>,
    /// The height at which each of `vegetation` stands, in the same order.
    pub vegetation_heights: Vec<f32>,
    /// How far each of `vegetation` leans (bushes only), in the same order.
    pub vegetation_tilts: Vec<Tilt>,
    /// What the vegetation stage did; `None` when the stage is off.
    pub vegetation_report: Option<VegetationReport>,
    /// The measures of the water stage; `None` with the stage off or with no water on the map.
    pub water_report: Option<WaterReport>,
    /// The wire pieces of the power lines, written to the world after the trees. Empty when the stage is off.
    pub wires: Vec<WirePiece>,
    /// What the power line stage did; `None` when the stage is off.
    pub power_report: Option<PowerReport>,
    /// The buildings of the map, the plan behind them and what was found of them; `None` when the stage is off or has
    /// nothing to do. Their objects are among `objects`, and `heightmap` is the terrain they shaped.
    pub buildings: Option<BuildingStage>,
    /// The numbers of the buildings, the `buildings` section of `build/report.json`; `None` when the stage is off, and
    /// all zeros when it is on and has nothing to build.
    pub building_report: Option<naves_core::buildings::BuildingReport>,
    /// The map as built before the power lines, with the lines of OpenStreetMap; `None` unless
    /// [`Stages::keep_surroundings`] is on.
    pub surroundings: Option<Surroundings>,
    /// The road graph the roads were placed from: after the changes of the buildings and the clean-up, so what is joined
    /// to what as built. `None` unless [`Stages::keep_surroundings`] is on.
    pub road_graph: Option<RoadGraph>,
    /// The water as it is built, for tools that measure it. `None` unless [`Stages::keep_surroundings`] is on, and on a map
    /// with no water.
    pub water_built: Option<WaterBuilt>,
}

/// The water of a build as it was built ([`Generated::water_built`]).
#[derive(Debug, Clone)]
pub struct WaterBuilt {
    /// The flow network on the lines it is built on.
    pub network: FlowNetwork,
    /// The levels along it.
    pub levels: naves_core::water::levels::Levels,
    /// Where roads and railways cross it, and what was made there.
    pub crossings: Vec<naves_core::water::crossings::WaterCrossing>,
    /// What the crossings take of the reaches.
    pub spans: naves_core::water::crossings::Spans,
    /// The water that is laid.
    pub sheets: Vec<naves_core::water::wet::WaterSheet>,
    /// The roads as built, then the railways.
    pub strips: Vec<RoadStrip>,
}

/// The roads of a project: nothing when it has none.
struct Roads {
    net: PlacedNetwork,
    graph: RoadGraph,
    profiles: Profiles,
    junctions: Junctions,
    conformed: Option<Conformed>,
    catalog: Option<PieceCatalog>,
    /// Counts `(asked, made, stored)` from the build's fit memo.
    fit_memo: (u64, u64, u64),
    /// The dips of the final placement and what is done about each.
    dips: Vec<(Dip, DipAction)>,
    /// What the grid height solve could not keep; empty for the per-joint solve, which reports through
    /// [`Conformed`] instead.
    grid_findings: Vec<Violation>,
    /// The railways' track, placed and solved, with the rail stage on and a rail to place.
    rail_track: Option<RailTrack>,
    /// What the corridor step made of the graph; `None` when the stage is off or no two members are neighbours.
    corridor: Option<crate::corridor_stage::CorridorReport>,
    /// The water of the map as the stage read, solved and dug it; `None` with the water stage off.
    water: Option<WaterPlan>,
    /// The slabs under the roads before the ends of decks that are too short for the river under them.
    aprons: Vec<BridgeSpan>,
    /// The vertices dug under them, with the height each had before.
    under_aprons: BTreeMap<usize, f32>,
}

/// The roads and streams read from OpenStreetMap, with the hand-made edits applied.
struct Read {
    features: Vec<Feature>,
    /// What the rules of the buildings change on the roads of `features`: nothing without the small streets.
    changes: RoadChanges,
    /// Streams, rivers and canals in map metres: what road planning crosses only as often as the drawn line does.
    water: Vec<Vec<(f64, f64)>>,
    /// The water under bridges and dips: the lines of `water` and the ditches and drains, each with its kind and
    /// width (see [`bridge_water_lines`]). A dip over one of these is reported rather than filled; road planning
    /// keeps `water`, because a ditch is a shallow cut that a road crosses anywhere.
    bridge_water: Vec<WaterLine>,
    /// The waterways and their points as the water stage reads them, in map metres; empty with the stage off. They are
    /// not in `features`: no road stage sees them (water plan Task 5).
    water_features: Vec<Feature>,
    /// The areas water lies in (lakes, ponds, reservoirs, the areas of rivers and the wetlands) with their ids and their
    /// holes, in map metres; empty with the stage off (water plan Task 5).
    water_areas: Vec<naves_core::water::WaterArea>,
    /// The ids of the road ways tagged `ford` other than `no`; empty with the water stage off (the road ways do not keep
    /// the tag).
    ford_ways: BTreeSet<i64>,
    /// The bridges for cars that are only painted: the way and where it is.
    painted_bridges: Vec<(i64, (f64, f64))>,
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
    /// The ids of the railway ways tagged `usage=industrial` (only with the rail stage on): a standard-gauge line of
    /// one may use the small track set where the standard one cannot follow it.
    rail_industrial: BTreeSet<i64>,
    /// The railway points of the extract in map metres (only with the rail stage on): the tags of level crossings and
    /// the like.
    rail_nodes: Vec<naves_core::railgraph::RailNode>,
    /// The `railway=platform` ways in map metres (only with the rail stage on): what station platforms follow.
    rail_platforms: Vec<Vec<(f64, f64)>>,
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
    /// The railway ways of the extract ([`rail_ways_from`]). Kept apart from `ways` so that the editor and the road graph
    /// see none; the build reads them only with the rail stage on. Way edits do not reach them.
    pub rails: Vec<OsmWay>,
    /// The railway points of the extract ([`rail_nodes_from`]): kept apart like [`Source::rails`].
    pub rail_nodes: Vec<OsmRailNode>,
    /// The `railway=platform` ways of the extract ([`rail_platforms_from`]): kept apart like [`Source::rails`].
    pub rail_platforms: Vec<OsmWay>,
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
    // the editor's source: it may be handed to a build with any stages, so it has the railways too
    read_source_with(project_dir, project, data.as_deref(), true)
}

/// As [`read_source`], with the project's OSM data already loaded (`None` for a project without OSM extracts). With
/// `rail` false the railway ways, points and platforms are not read ([`Source::rails`] and its kin stay empty): the
/// build's own read with the rail stage off, which never looks at them.
pub(crate) fn read_source_with(
    project_dir: &Path,
    project: &Project,
    data: Option<&OsmData>,
    rail: bool,
) -> Result<Source, BuildError> {
    let frame = MapGeo::new(project).map_err(HeightmapError::from)?;
    let (extract, rails, rail_nodes, rail_platforms) = match data {
        Some(data) => {
            let window = frame.window(WAY_MARGIN_M).map_err(HeightmapError::from)?;
            if rail {
                (
                    ways_from(data, window),
                    rail_ways_from(data, window),
                    rail_nodes_from(data, window),
                    rail_platforms_from(data, window),
                )
            } else {
                (ways_from(data, window), Vec::new(), Vec::new(), Vec::new())
            }
        }
        None => (OsmWays::default(), Vec::new(), Vec::new(), Vec::new()),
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
    let objects = object_edits(project_dir)?;
    Ok(Source {
        frame,
        map_size_m: project.map_size_m(),
        extract,
        edits,
        ways,
        rails,
        rail_nodes,
        rail_platforms,
        report,
        terrain,
        ground,
        objects,
    })
}

/// The archive of the game that holds most plants and is in every install.
const PLANTS_PBO: &str = "plants.pbo";

/// Where the game's plant archive should be, if the install has none.
pub(crate) fn missing_plants(tools: &Tools) -> Option<PathBuf> {
    plant_archive(&tools.dayz_server, PLANTS_PBO)
        .is_none()
        .then(|| tools.dayz_server.join("addons/plants.pbo"))
}

/// `edits/objects.toml` of the project.
fn object_edits(project_dir: &Path) -> Result<ObjectEdits, BuildError> {
    ObjectEdits::load(project_dir).map_err(|source| BuildError::Edits {
        path: project_dir.join("edits/objects.toml"),
        source,
    })
}

/// The edits of generated objects, in map metres, and the entries of `objects` that cannot be projected.
/// `edits/objects.toml` is where they live now; `edits/overrides.toml` is the old file, still read for a project that
/// was not migrated, and what `objects.toml` has wins.
#[expect(
    clippy::type_complexity,
    reason = "the pair of `ObjectEdits::to_overrides`, passed on"
)]
fn generated_edits(
    project_dir: &Path,
    objects: &ObjectEdits,
    frame: &MapGeo,
) -> Result<(Overrides, Vec<(u64, (f64, f64))>), BuildError> {
    let old = Overrides::load(project_dir)?;
    let (mut overrides, unprojected) = objects.to_overrides(frame);
    let new_ids: BTreeSet<&ObjectId> = objects.objects.iter().map(|e| &e.object).collect();
    overrides.edits = old
        .edits
        .into_iter()
        .filter(|edit| !new_ids.contains(&edit.id))
        .chain(overrides.edits)
        .collect();
    Ok((overrides, unprojected))
}

/// Whether the map gets a plant of `plants.pbo`: one that is generated, or a tree that the user moved or replaced,
/// which stays where the user has it at a density of 0 too.
fn wants_plants(project: &Project, edits: &[PinnedEdit]) -> bool {
    let of_the_archive = |edit: &PinnedEdit| {
        let model = match &edit.edit {
            Override::Moved { .. } => &edit.generated_model,
            Override::Replaced { model } => model,
            Override::Deleted => return false,
        };
        edit.id.preset == TREE_PRESET
            && plant_archives_of([model.as_str()])
                .iter()
                .any(|archive| archive.pbo == PLANTS_PBO)
    };
    project.vegetation.density > 0.0 || edits.iter().any(of_the_archive)
}

/// Where the game's plant archive should be, if the project needs it ([`wants_plants`]) and the install has none.
///
/// # Errors
/// [`BuildError`] if the edits cannot be read.
pub(crate) fn needed_plants(
    project_dir: &Path,
    project: &Project,
    tools: &Tools,
) -> Result<Option<PathBuf>, BuildError> {
    let Some(plants) = missing_plants(tools) else {
        return Ok(None);
    };
    let frame = MapGeo::new(project).map_err(HeightmapError::from)?;
    let (overrides, _) = generated_edits(project_dir, &object_edits(project_dir)?, &frame)?;
    Ok(wants_plants(project, &overrides.edits).then_some(plants))
}

/// What the vegetation can be made from.
struct PlantInputs {
    /// Whether the vegetation stage runs, and with it the forest objects and the rocks.
    vegetation: bool,
    /// The project without its tree cover files, when one cannot be read and nothing is planted by them.
    without_cover: Option<Project>,
    /// What is missing.
    warning: Option<String>,
}

/// What a map is made of when a file that its plants need is missing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WithoutPlants {
    /// Everything else, with a warning: the editor and the MCP server.
    LeaveOut,
    /// Nothing: a build stops, also when the file went after it had looked for it (see `build`).
    Refuse,
}

/// Looks for the game's plants and the tree cover files before anything is made. Without one that the map needs, it is
/// made without the vegetation and all that stands on it, or refused.
fn plant_inputs(
    project_dir: &Path,
    project: &Project,
    tools: &Tools,
    stages: Stages,
    edits: &[PinnedEdit],
    without: WithoutPlants,
) -> Result<PlantInputs, BuildError> {
    let mut found = PlantInputs {
        vegetation: stages.vegetation,
        without_cover: None,
        warning: None,
    };
    if !stages.vegetation {
        return Ok(found);
    }
    let left_out = "the vegetation, the forest objects and the rocks are left out";
    if let Some(plants) = missing_plants(tools).filter(|_| wants_plants(project, edits)) {
        if without == WithoutPlants::Refuse {
            return Err(BuildError::NoPlants(plants));
        }
        found.vegetation = false;
        found.warning = Some(format!(
            "{left_out}: {} is not in the DayZ Server install (set DAYZ_SERVER or Settings, External tools)",
            plants.display()
        ));
    } else if let Some(error) = unreadable_tree_cover(project_dir, project)? {
        if project.plants_nothing() {
            let mut uncovered = project.clone();
            uncovered.sources.tree_cover.clear();
            found.without_cover = Some(uncovered);
            found.warning = Some(format!("the tree cover files are not used: {error}"));
        } else if without == WithoutPlants::Refuse {
            return Err(error.into());
        } else {
            found.vegetation = false;
            found.warning = Some(format!(
                "{left_out}: {error} (restore the file, fetch it again with `naves treecover fetch --refresh` if it \
                 came from there, or take its entry out of sources.tree_cover in naves.toml)"
            ));
        }
    }
    Ok(found)
}

/// `stages` as `project` lets them run: `[rail] build = false` takes the rail stage out, `[water] build = false` the water
/// stage.
fn built_stages(stages: Stages, project: &Project) -> Stages {
    Stages {
        rail: stages.rail && project.rail.build,
        water: stages.water && project.water.build,
        crosses: stages.crosses && project.crosses.build,
        ..stages
    }
}

/// Whether the OpenStreetMap copy has a railway way in the window of the map.
fn has_railway(data: Option<&OsmData>, frame: &MapGeo) -> Result<bool, BuildError> {
    let Some(data) = data else {
        return Ok(false);
    };
    let window = frame.window(WAY_MARGIN_M).map_err(HeightmapError::from)?;
    Ok(!rail_ways_from(data, window).is_empty())
}

/// Whether the OpenStreetMap copy has a waterway or a lake in the window of the map.
fn has_water(data: Option<&OsmData>, frame: &MapGeo) -> Result<bool, BuildError> {
    let Some(data) = data else {
        return Ok(false);
    };
    let window = frame.window(0.0).map_err(HeightmapError::from)?;
    Ok(!naves_core::osm::water_ways_from(data, window).is_empty()
        || !naves_core::water::water_areas(data, frame).is_empty())
}

/// The ids of the road ways tagged `ford` other than `no`, read with the water stage on.
fn ford_ways(data: Option<&OsmData>, water: bool) -> BTreeSet<i64> {
    data.filter(|_| water).map_or_else(BTreeSet::new, |data| {
        data.ways
            .values()
            .filter(|way| {
                way.tags.contains_key("highway")
                    && way.tags.get("ford").is_some_and(|ford| ford != "no")
            })
            .map(|way| way.id)
            .collect()
    })
}

/// The outlines of the lots of the OpenStreetMap copy with the edits of `source`: a driveway with a bridge in a lot is no
/// road. The lots are assessed later.
fn drawn_lots(
    data: Option<&OsmData>,
    source: &Source,
    frame: &MapGeo,
) -> Result<Vec<LotArea>, BuildError> {
    let Some(data) = data.filter(|_| LOTS_ENABLED) else {
        return Ok(Vec::new());
    };
    let window = frame.window(WAY_MARGIN_M).map_err(HeightmapError::from)?;
    let read = naves_core::osm::land_from(data, window).lots;
    let (lots, _) = apply_lot_edits(&read, &source.extract, &source.edits);
    let land = OsmLand {
        lots,
        ..OsmLand::default()
    };
    Ok(naves_core::lot::areas(&land, frame).0)
}

#[expect(
    clippy::too_many_arguments,
    reason = "one input per source and switch, as the reads of the build need them"
)]
fn read_features(
    project: &Project,
    project_dir: &Path,
    frame: &MapGeo,
    rail: bool,
    water: bool,
    source: Option<Source>,
    data: Option<&OsmData>,
    progress: &dyn Fn(&str),
) -> Result<Read, BuildError> {
    let rail = rail && project.rail.build;
    let water = water && project.water.build;
    let source = if let Some(source) = source {
        source
    } else {
        if data.is_some() {
            progress("Reading the roads");
        }
        read_source_with(project_dir, project, data, rail)?
    };
    let map_size = project.map_size_m();
    let lots = drawn_lots(data, &source, frame)?;
    let mut features = road_features_beside(&source.ways, frame, map_size, &lots);
    let painted_bridges = naves_core::features::painted_bridges(&source.ways.ways, &features);
    // with the rail stage off no rail-derived feature, not even the path of an abandoned trackbed, is made
    if rail {
        features.extend(rail_features(&source.rails, frame, map_size));
    }
    // the water of the map: its waterways and their points, and the areas water lies in. They are read here and nowhere
    // else, and only with the stage on, so that a build with it off is the build it was
    // (`with_water_off_the_build_is_unchanged`)
    let (water_features, water_areas) = if water {
        data.map_or_else(
            || (Vec::new(), Vec::new()),
            |data| {
                let window = match frame.window(0.0) {
                    Ok(window) => window,
                    Err(error) => {
                        tracing::warn!("the map has no window on the globe: {error}");
                        return (Vec::new(), Vec::new());
                    }
                };
                let ways = naves_core::osm::water_ways_from(data, window);
                let nodes = naves_core::osm::water_nodes_from(data, window);
                let areas = naves_core::water::water_areas(data, frame);
                let features =
                    naves_core::features::water_features(&ways, &nodes, &areas, frame, map_size);
                (features, areas)
            },
        )
    } else {
        (Vec::new(), Vec::new())
    };
    Ok(Read {
        features,
        changes: RoadChanges::default(),
        water_features,
        water_areas,
        painted_bridges,
        ford_ways: ford_ways(data, water),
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
        rail_nodes: if rail {
            source
                .rail_nodes
                .iter()
                .filter_map(|n| {
                    // a node that cannot be projected is no point of the map
                    Some(naves_core::railgraph::RailNode {
                        id: n.id,
                        point: frame.to_map(n.lat, n.lon).ok()?,
                        tags: n.tags.clone(),
                    })
                })
                .collect()
        } else {
            Vec::new()
        },
        rail_platforms: if rail {
            source
                .rail_platforms
                .iter()
                .map(|w| {
                    // a point that cannot be projected is no point of the way
                    w.points
                        .iter()
                        .filter_map(|&(lat, lon)| frame.to_map(lat, lon).ok())
                        .collect()
                })
                .collect()
        } else {
            Vec::new()
        },
        rail_industrial: if rail {
            source
                .rails
                .iter()
                .filter(|w| w.tags.get("usage").map(String::as_str) == Some("industrial"))
                .map(|w| w.id)
                .collect()
        } else {
            BTreeSet::new()
        },
    })
}

/// What the build reads of the project for its road stages: the roads and the railways as features with the hand-made edits
/// applied, the streams and the water under bridges. For tools that measure the build's placement ([`plan_roads_as_built`])
/// with the build's own inputs.
pub struct BuildRead {
    read: Read,
}

impl BuildRead {
    /// The features of the build: roads, and with the rail stage on the railways.
    #[must_use]
    pub fn features(&self) -> &[Feature] {
        &self.read.features
    }

    /// The features, to change before a placement (a measurement that switches a feature kind off).
    pub fn features_mut(&mut self) -> &mut Vec<Feature> {
        &mut self.read.features
    }

    /// What the rules of the buildings change on the roads of [`BuildRead::features`].
    #[must_use]
    pub fn changes(&self) -> &RoadChanges {
        &self.read.changes
    }

    /// The streams, rivers and canals in map metres: what road planning crosses only as often as the drawn line does.
    #[must_use]
    pub fn water(&self) -> &[Vec<(f64, f64)>] {
        &self.read.water
    }

    /// The water under bridges and dips ([`bridge_water_lines`]).
    #[must_use]
    pub fn bridge_water(&self) -> &[WaterLine] {
        &self.read.bridge_water
    }
}

/// Rule 1 of the buildings design (6.6): makes the town streets of `read` small and, unless `pieces` are the brown
/// ones, notes which parts of its 7 m roads are grey. The villages and towns come from the buildings of OpenStreetMap,
/// whether the build places buildings or not; without `data` every road is brown. Returns every road that changed.
fn change_streets(
    read: &mut Read,
    pieces: StreetPieces,
    data: Option<&OsmData>,
    frame: &MapGeo,
    scale: &naves_core::project::Scale,
) -> Vec<ChangedRoad> {
    let _span = tracing::debug_span!("stage.change_streets").entered();
    small_streets(&mut read.features);
    let graph = build_graph(&read.features);
    if let Some(data) = data.filter(|_| pieces.has_grey()) {
        let sites = read_sites(data, frame, scale).sites;
        let found = groups(&sites, scale);
        grey_roads(&graph, &sites, &found, scale, &mut read.changes);
    }
    changed_roads(
        &read.features,
        &graph,
        &read.changes,
        &way_names(read, data),
    )
}

/// The name of each way, from the edits of `edits/ways.toml` and else from the OpenStreetMap copy: what a road that
/// changed is reported with.
fn way_names<'a>(read: &'a Read, data: Option<&'a OsmData>) -> impl Fn(i64) -> Option<String> + 'a {
    // a way the user drew has its name in the edits, and so has a way whose edit names it
    let edited: BTreeMap<i64, &'a String> = read
        .way_edits
        .ways
        .iter()
        .filter_map(|edit| Some((edit.id.raw()?, edit.tags.get("name")?)))
        .collect();
    move |way: i64| {
        let in_osm = || data?.ways.get(&way)?.tags.get("name");
        edited.get(&way).copied().or_else(in_osm).cloned()
    }
}

/// Reads the project like the build does (`edits/ways.toml` applied; the railways only with `rail`, the water only with
/// `water`), for [`plan_roads_as_built`]. The town streets are made small where the build's switch is on
/// (`SMALL_STREETS_ENABLED`), with the pieces of [`StreetPieces::default`].
///
/// # Errors
/// [`BuildError`] as the build's own read: a damaged edits file, a projection that cannot be made.
pub fn read_as_built(
    project_dir: &Path,
    project: &Project,
    frame: &MapGeo,
    rail: bool,
    water: bool,
    data: Option<&OsmData>,
    progress: &dyn Fn(&str),
) -> Result<BuildRead, BuildError> {
    read_features(
        project,
        project_dir,
        frame,
        rail,
        water,
        None,
        data,
        progress,
    )
    .map(|mut read| {
        if SMALL_STREETS_ENABLED {
            change_streets(
                &mut read,
                StreetPieces::default(),
                data,
                frame,
                &project.scale,
            );
        }
        BuildRead { read }
    })
}

/// [`plan_roads_with`] with exactly the inputs the build gives its placement: the water under bridges, the railways and
/// their options (`[rail] max_grade` of `project`), so that the corridor step runs and the track is placed with the roads.
///
/// # Errors
/// As [`plan_roads`].
#[expect(clippy::too_many_arguments, reason = "one input per source and switch")]
pub fn plan_roads_as_built(
    read: &BuildRead,
    project: &Project,
    catalog: &PieceCatalog,
    base: &Heightmap,
    lakes: &[LandPolygon],
    frame: &MapGeo,
    stages: Stages,
    lots: &[LotArea],
    progress: &dyn Fn(&str),
) -> Result<RoadPlan, BuildError> {
    plan_roads_as_built_switched(
        read,
        project,
        catalog,
        base,
        lakes,
        frame,
        stages,
        lots,
        netclean::Switches::DEFAULT,
        progress,
    )
}

/// [`plan_roads_as_built`] with the switches of the clean-up's simplification steps as an argument instead of the
/// constants (see [`fitted_graph_switched`]). For measurement of a step before it is switched on.
///
/// # Errors
/// As [`plan_roads`].
#[expect(clippy::too_many_arguments, reason = "one input per source and switch")]
pub fn plan_roads_as_built_switched(
    read: &BuildRead,
    project: &Project,
    catalog: &PieceCatalog,
    base: &Heightmap,
    lakes: &[LandPolygon],
    frame: &MapGeo,
    stages: Stages,
    lots: &[LotArea],
    switches: netclean::Switches,
    progress: &dyn Fn(&str),
) -> Result<RoadPlan, BuildError> {
    let read = &read.read;
    let stages = built_stages(stages, project);
    let areas = water_areas(lakes, frame);
    // the water stage's network is the build's own reading of the OpenStreetMap copy
    let water_in = stages
        .water
        .then(|| water_in_reading(read, base, project.water.lake_depth_m, progress))
        .flatten();
    plan_roads_from(
        &read.features,
        &read.changes,
        catalog,
        base,
        &read.water,
        &read.bridge_water,
        lakes,
        frame,
        stages,
        lots,
        stages.rail.then_some(RailOptions {
            industrial: &read.rail_industrial,
            max_grade: project.rail.max_grade,
            nodes: &read.rail_nodes,
            platforms: &read.rail_platforms,
            areas: &areas,
        }),
        water_in,
        switches,
        &Stop::NEVER,
        progress,
    )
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
    place_once_rails(graph, catalog, base, lots, entries, lines, levelled, None)
        .map(|(placed, _)| placed)
}

/// The railways of a placement: the track of the final graph's rails, placed, to be solved in one
/// with the roads.
#[derive(Clone, Copy)]
pub struct RailInput<'a> {
    /// The rail stretches ([`FittedGraph::rails`]): they join the graph the height solve is given
    /// ([`naves_core::roadnet::join_rails`]).
    pub rails: &'a naves_core::roadnet::Rails,
    /// The track pieces, one chain per unbroken run of track ([`naves_core::roadplace::rail_chains`]).
    pub chains: &'a [Vec<PlacedRoad>],
    /// The steepest grade of a railway (`[rail] max_grade`).
    pub max_grade: f64,
    /// The stretches that meet the branch end of a turnout ([`RailTrack::branch_ties`]): held at the turnout's height there.
    pub branch_ties: &'a [LevelTie],
    /// The railway points of the extract, for the tags of level crossings ([`classify_crossings`]).
    pub nodes: &'a [naves_core::railgraph::RailNode],
    /// The graph of the roads and rails before the water cut them, or `None`: the class of a crossing is read on it.
    pub uncut: Option<&'a RoadGraph>,
}

/// Whether a stretch of `rails` carries a track on the ground or on a bridge: not in a tunnel and not an abandoned
/// trackbed. What the corridor step has to make room for without the water stage.
fn has_track(rails: &naves_core::roadnet::Rails, features: &[Feature]) -> bool {
    rails
        .stretches
        .iter()
        .any(|stretch| stretch.family.is_rail() && !stretch.tunnel && !trackbed(stretch, features))
}

/// The bank ties of the lines as the two height solves take them (spec 6.2): two members side by side may differ in height by
/// no more than the slope between them takes.
///
/// **The bridges and tunnels that carry one member of a pair over or under the other are held first**
/// ([`crate::corridor_stage::bridge_holds`]), so that no tie pulls a deck to the line it passes over: a tie is no bank where
/// the clearance of the crossing sets the heights (plan Task 16, ruling of fix round 1: only a grade-separated pair loses its
/// ties — a level crossing, a bridge over a stream and a side arm at a bridge's end node keep theirs).
fn banks_of(
    graph: &RoadGraph,
    rails: &naves_core::roadnet::Rails,
    bridge_water: &[WaterLine],
    catalog: &PieceCatalog,
    tracks: &dyn Fn(&naves_core::roadnet::Stretch) -> u8,
) -> Vec<naves_core::corridor::BankTie> {
    let mut lines =
        crate::corridor_stage::members(graph, rails, bridge_water, catalog, tracks, false);
    // a trackbed is a member of the corridor step only: the height solves have laid it as a path from the start and make no
    // bank tie for it, so a build's heights are what they were
    lines.retain(|member| !member.trackbed);
    crate::corridor_stage::bridge_holds(&mut lines, graph, rails);
    naves_core::corridor::bank_ties(&lines)
}

/// Whether `stretch` is a bridge built as a fill that stands high enough over a stream for a pipe to show.
fn fill_shows_pipes(stretch: &naves_core::roadnet::Stretch) -> bool {
    use naves_core::bridgekind::{BridgeKind, COVER_M, PIPE_SHOW_M};
    let Some(BridgeKind::Culvert { crossings, .. }) = &stretch.bridge_kind else {
        return false;
    };
    crossings.iter().any(|c| c.height >= COVER_M + PIPE_SHOW_M)
}

/// The roads that may be tied to water beside them: those on the ground (a deck and a tunnel stand beside no water, and no
/// railway or trackbed is tied), each with the holds of the bridges and tunnels it leads up to.
fn roads_beside_water(
    graph: &RoadGraph,
    rails: &naves_core::roadnet::Rails,
    catalog: &PieceCatalog,
    tracks: &dyn Fn(&naves_core::roadnet::Stretch) -> u8,
) -> Vec<naves_core::corridor::Member> {
    // a bridge built as a fill over culvert pipes is a bridge to its approaches still: the fill stands as high as the pipes
    // ask, so the water's bank top does not cap the road leading up to it
    let mut graph = graph.clone();
    for stretch in &mut graph.stretches {
        stretch.bridge |= fill_shows_pipes(stretch);
    }
    let graph = &graph;
    let mut lines = crate::corridor_stage::members(graph, rails, &[], catalog, tracks, false);
    crate::corridor_stage::bridge_holds(&mut lines, graph, rails);
    let grounded: BTreeSet<&str> = graph
        .stretches
        .iter()
        .filter(|stretch| !stretch.bridge && !stretch.tunnel)
        .map(|stretch| stretch.id.as_str())
        .collect();
    lines.retain(|member| {
        member.kind == naves_core::corridor::Kind::Road
            && !member.trackbed
            && grounded.contains(member.id.as_str())
    });
    lines
}

/// The ties of the roads that run beside the water of `plan`, together with the water's own floor ties `floors`, one
/// owner per place ([`naves_core::corridor::water_bank_ties`]). No railway is tied to water, and a ford has its own.
fn water_pair_ties(
    graph: &RoadGraph,
    rails: &naves_core::roadnet::Rails,
    plan: &WaterPlan,
    catalog: &PieceCatalog,
    tracks: &dyn Fn(&naves_core::roadnet::Stretch) -> u8,
    floors: Vec<naves_core::corridor::BankTie>,
) -> Vec<naves_core::corridor::BankTie> {
    let _span = tracing::debug_span!("fn.water_pair_ties").entered();
    let mut lines = roads_beside_water(graph, rails, catalog, tracks);
    // the reaches as the network has them, on the lines the corridor step made, which the levels were solved along
    // a creek is dry: no road has to stand over it
    lines.extend(
        plan.network
            .reaches
            .iter()
            .filter(|reach| reach.class != WaterClass::Creek)
            .map(water_member),
    );
    naves_core::corridor::water_bank_ties(
        &lines,
        &open_bank_top(plan),
        &|at| plan.fords.iter().any(|ford| ford.holds(at)),
        floors,
    )
}

/// The water surface at a map point, for the grid solve's own rule (`GridInput::water_level`, water plan Task 5,
/// ruling F9): `None` with the water stage off, so that the rule makes no row and the build is the build it was.
fn water_level_at(
    water: Option<&naves_core::water::beds::Water<'_>>,
    x: f64,
    y: f64,
) -> Option<f64> {
    water.and_then(|water| water.surface_at((x, y)))
}

/// The water the build reads before the corridor step (water plan Task 5, ruling 8), from the build's own reading of the
/// map: the flow network of its waterways and areas, and what reading it found. `None` with the water stage off.
///
/// The build and [`plan_roads_as_built`] both take it from here, so a measurement and a build read the same water (review
/// finding M8).
fn water_in_reading(
    read: &Read,
    base: &Heightmap,
    lake_depth_m: f64,
    progress: &dyn Fn(&str),
) -> Option<WaterIn> {
    let _span = tracing::debug_span!("stage.water_network").entered();
    if read.water_features.is_empty() && read.water_areas.is_empty() {
        return None;
    }
    let started = std::time::Instant::now();
    let (network, findings) =
        naves_core::water::network::flow_network(&read.water_features, &read.water_areas, base);
    progress(&format!(
        "Water network: {} reaches, {} areas ({:.2} s)",
        network.reaches.len(),
        network.lakes.len(),
        started.elapsed().as_secs_f64()
    ));
    let started = std::time::Instant::now();
    let (moved_off, spurs) = off_spurs(&network, &read.features, &read.ford_ways, base);
    progress(&format!(
        "Water off spurs: {} waterways moved over {:.0} m ({:.2} s)",
        spurs.reaches,
        spurs.metres,
        started.elapsed().as_secs_f64()
    ));
    Some(WaterIn {
        network: moved_off,
        drawn: network,
        spurs,
        findings,
        lake_depth_m,
        features: read.water_features.clone(),
        ford_ways: read.ford_ways.clone(),
    })
}

/// The reaches of `network` that are drawn across a spur moved into lower ground (water plan Task 8b), keeping the
/// crossings with the roads and railways of `features` and their room beside them; `ford_ways` are the road ways tagged
/// `ford`.
fn off_spurs(
    network: &FlowNetwork,
    features: &[Feature],
    ford_ways: &BTreeSet<i64>,
    base: &Heightmap,
) -> (FlowNetwork, SpurMoves) {
    let _span = tracing::debug_span!("stage.water_spurs").entered();
    let ways: Vec<Way> = features
        .iter()
        .filter_map(|f| {
            let member = crate::corridor_stage::way_member(f)?;
            Some(Way {
                member,
                ford: ford_ways.contains(&f.way_id),
            })
        })
        .collect();
    naves_core::water::spurs::move_off_spurs(network, &ways, base)
}

/// The water lines under bridges and dips as they are once the reaches of `input` are off the spurs: what the corridor
/// step reads and moves on from.
fn lines_off_spurs(lines: &[WaterLine], input: &WaterIn) -> Vec<WaterLine> {
    lines_as_built(lines, &moved_reaches(&input.drawn, &input.network))
}

/// The water lines under the bridges as the build has them: `lines` with the stretches of the reaches of `network` that
/// the corridor step moved (`moved`) put where it built them. With the water stage off there is no network and no move.
fn water_as_built(
    lines: &[WaterLine],
    network: Option<&FlowNetwork>,
    moved: WaterMoves<'_>,
) -> Vec<WaterLine> {
    let Some(network) = network else {
        return lines.to_vec();
    };
    let (moved_lines, moved_nodes) = water_line_map(moved);
    let built = network.clone().with_lines(&moved_lines, &moved_nodes);
    lines_as_built(lines, &moved_reaches(network, &built))
}

/// The lines of `network` that are the upper course of a river, as the corridor step left them (`moved`).
fn upper_as_built(
    network: Option<&FlowNetwork>,
    moved: WaterMoves<'_>,
) -> Vec<Vec<naves_core::corridor::Pt>> {
    let (moved_lines, moved_nodes) = water_line_map(moved);
    network.map_or_else(Vec::new, |network| {
        let built = network.clone().with_lines(&moved_lines, &moved_nodes);
        naves_core::water::upper::upper_lines(&built)
    })
}

/// The bridges of the roads of `graph`, which hold the water where it crosses them. A bridge that is built as a fill over
/// pipes is one of them: its pipes are fitted to the crossing already, and would lie beside water that moved.
fn bridges_over_water(
    graph: &RoadGraph,
) -> impl Iterator<Item = naves_core::water::aside::Built> + '_ {
    let culvert = |s: &naves_core::roadnet::Stretch| {
        matches!(
            s.bridge_kind,
            Some(naves_core::bridgekind::BridgeKind::Culvert { .. })
        )
    };
    graph
        .stretches
        .iter()
        .filter(move |s| (s.bridge || culvert(s)) && !s.tunnel && !s.family.is_rail())
        .map(|s| naves_core::water::aside::Built {
            line: s.points.clone(),
            half_m: s.family.width_m() / 2.0,
            kind: naves_core::water::aside::BuiltKind::Bridge,
        })
}

/// The findings of the rivers drawn as areas that lack the room of a bed beside a road or a track and stay where they are.
fn stayed_findings(stayed: &[naves_core::water::aside::Stayed]) -> Vec<Violation> {
    stayed
        .iter()
        .map(|river| Violation {
            rule: Rule::RoadWaterConflict,
            at: river.at,
            message: format!(
                "The river {} lacks the room of a bed beside the roads, tracks and lots along it over {:.0} m, first here: it \
                 is drawn as an area and stays on its line, so its water is narrow or interrupted there",
                river.reach,
                river.metres.max(1.0)
            ),
        })
        .collect()
}

/// The network of `input` on the lines the corridor step made (`moved`), and from there beside
/// the roads of `graph` as their pieces are `laid`, the tracks of `rails` and the `lots`, which all stay where they are
/// ([`naves_core::water::aside`]): the first network has the lines of the corridor step, the second those it is built on. With
/// them come the findings of the rivers that would have to move and may not.
fn water_beside_built(
    input: &WaterIn,
    moved: WaterMoves<'_>,
    (graph, laid, rails): (&RoadGraph, &PlacedNetwork, &naves_core::roadnet::Rails),
    lots: &[LotSurface],
    features: &[Feature],
    base: &Heightmap,
    progress: &dyn Fn(&str),
) -> (FlowNetwork, FlowNetwork, Vec<Violation>) {
    use naves_core::water::aside::{Built, BuiltKind, step_aside};
    let _span = tracing::debug_span!("stage.water_beside_built").entered();
    let (lines, nodes) = water_line_map(moved);
    let network = input.network.clone().with_lines(&lines, &nodes);
    let trackbeds = trackbed_ways(features);
    let tracks = tracks_per_stretch(features);
    let of = |line: Vec<(f64, f64)>, width: f64, kind| Built {
        line,
        half_m: width / 2.0,
        kind,
    };
    let drawn = graph
        .stretches
        .iter()
        .filter(|s| !s.tunnel && !s.family.is_rail())
        .map(|s| of(s.points.clone(), 0.0, BuiltKind::Drawn));
    // a bridge of the map holds the water where it crosses, and so do the pieces laid for it
    let decks = bridges_over_water(graph);
    let roads = laid.roads.iter().map(|piece| {
        let kind = if piece.kind == PlacedKind::Bridge {
            BuiltKind::Bridge
        } else {
            BuiltKind::Ground
        };
        of(line_of_piece(piece), piece.width, kind)
    });
    let railways = rails
        .stretches
        .iter()
        .filter(|s| !s.tunnel && s.family.is_rail())
        .map(|s| {
            let trackbed = stretch_ways(&s.id).iter().any(|w| trackbeds.contains(w));
            let width = if trackbed {
                naves_core::rail::TRACKBED_PATH_M
            } else if tracks(s) >= 2 {
                naves_core::rail::RAIL_BED_DOUBLE_M
            } else {
                naves_core::rail::RAIL_BED_SINGLE_M
            };
            let kind = match (s.bridge, trackbed) {
                (true, _) => BuiltKind::Bridge,
                (false, true) => BuiltKind::Trackbed,
                (false, false) => BuiltKind::Ground,
            };
            of(s.points.clone(), width, kind)
        });
    let edges = lots.iter().flat_map(|lot| {
        lot.polygons.iter().map(|(ring, _)| {
            of(
                ring.clone(),
                f64::from(base.cell_m) / 2.0,
                BuiltKind::Ground,
            )
        })
    });
    let built: Vec<Built> = drawn
        .chain(decks)
        .chain(roads)
        .chain(railways)
        .chain(edges)
        .collect();
    let (aside, report) = step_aside(&network, &input.network, &built, base);
    progress(&format!(
        "Water beside roads and tracks: {} waterways moved over {:.0} m, {:.1} m at most; {:.0} m lack the room of a bed, \
         {:.0} m before",
        report.reaches, report.metres, report.furthest_m, report.short_m[1], report.short_m[0]
    ));
    (network, aside, stayed_findings(&report.stayed))
}

/// The line a piece takes from its start to its end, with the middle of its curve: the places of an arc.
fn line_of_piece(piece: &PlacedRoad) -> Vec<(f64, f64)> {
    let (a, b) = ((piece.start.x, piece.start.y), (piece.end.x, piece.end.y));
    let turn = (piece.end.heading - piece.start.heading + std::f64::consts::PI)
        .rem_euclid(std::f64::consts::TAU)
        - std::f64::consts::PI;
    // the arc stands out to the left of a turn to the right by the chord's half times the tangent of a quarter of the turn
    let out = (turn / 4.0).tan() / 2.0;
    let middle = (
        f64::midpoint(a.0, b.0) - (b.1 - a.1) * out,
        f64::midpoint(a.1, b.1) + (b.0 - a.0) * out,
    );
    if middle.0.is_finite() && middle.1.is_finite() {
        vec![a, middle, b]
    } else {
        vec![a, b]
    }
}

/// The rivers of `network` with how near their lines an abandoned railway gives way to them, in metres: half the bed, half
/// the path on the trackbed and the cell of ground a path keeps beside itself.
fn river_beds(network: &FlowNetwork, cell_m: f64) -> Vec<(Vec<(f64, f64)>, f64)> {
    network
        .reaches
        .iter()
        .filter(|reach| reach.class == WaterClass::River && reach.culverts.is_empty())
        .map(|reach| {
            let half =
                f64::midpoint(reach.channel.bed_m, naves_core::rail::TRACKBED_PATH_M) + cell_m;
            (reach.points.clone(), half)
        })
        .collect()
}

/// The water of the map with the levels along it: the levels solved on `network`, the network of `input` on the lines it is
/// built on. The beds, the water ties and the grid solve's own rule all read these
/// levels. Where the water of `network` made room beside a road or a track, it stands no higher than it does on
/// the line it has in `settled` ([`naves_core::water::aside::caps_as_before`]).
fn water_plan(
    input: WaterIn,
    (settled, network): (&FlowNetwork, FlowNetwork),
    base: &Heightmap,
    catalog: &PieceCatalog,
    progress: &dyn Fn(&str),
) -> WaterPlan {
    let _span = tracing::debug_span!("stage.water_levels").entered();
    let started = std::time::Instant::now();
    // what follows the water follows it from the line OpenStreetMap draws; what tells of the corridor step's moves
    // compares with the line the step was given
    let moved = moved_reaches(&input.drawn, &network);
    let moved_by_corridor = moved_reaches(&input.network, &network);
    let held = naves_core::water::aside::caps_as_before(settled, &network, base);
    let (levels, mut findings) =
        naves_core::water::levels::water_levels_under(&network, base, &held);
    findings.extend(input.findings);
    progress(&format!(
        "Water levels: {} reaches, {} lakes ({:.2} s)",
        network.reaches.len(),
        network.lakes.len(),
        started.elapsed().as_secs_f64()
    ));
    let planes = naves_core::water::pieces::lake_planes(base, &network, &levels, catalog);
    WaterPlan {
        network,
        levels,
        planes,
        lake_depth_m: input.lake_depth_m,
        findings,
        crossings: Vec::new(),
        spans: BTreeMap::new(),
        passages: Vec::new(),
        stands: Vec::new(),
        fords: Vec::new(),
        beds: None,
        crossing_counts: CrossingsReport::default(),
        features: input.features,
        ford_ways: input.ford_ways,
        moved,
        moved_by_corridor,
        held,
        spurs: input.spurs,
    }
}

/// Takes the water of `plan` down under the roads, tracks and lots that are built (`built` strips and `lots`): the levels
/// are solved again with the caps they put on them ([`naves_core::water::stands`]), and the planes of the lakes laid on
/// those. The road of a ford is in the water on purpose and caps nothing there. `decks` are the bridges
/// ([`decks_over`]), which the upper course of a river comes down under.
///
/// The heights of the roads are solved before, tied to the first levels, and do not change.
fn lower_under_roads(
    plan: &mut WaterPlan,
    built: &[RoadStrip],
    lots: &[AreaPatch],
    decks: &[naves_core::water::upper::DeckOver],
    base: &Heightmap,
    catalog: &PieceCatalog,
    progress: &dyn Fn(&str),
) {
    use naves_core::water::stands::{
        Caps, LAKE_LOWER_FOR_ROADS_M, REACH_LOWER_MAX_M, stands_of_lots, stands_of_strips,
    };
    let _span = tracing::debug_span!("stage.water_under_roads").entered();
    let cell = f64::from(base.cell_m);
    let mut stands = stands_of_strips(built);
    stands.extend(stands_of_lots(lots, base));
    // as far from the water as a place could cap it: its own half width counts there too
    stands.retain(|stand| {
        !plan
            .fords
            .iter()
            .any(|ford| ford.holds_within(stand.at, 2.0 * cell + stand.half_m))
    });
    let mut caps = Caps::of(
        &plan.network,
        &plan.levels,
        &plan.planes,
        &stands,
        cell,
        (REACH_LOWER_MAX_M, LAKE_LOWER_FOR_ROADS_M),
    );
    // what made room beside a road keeps to the level it had, and the water under a road or a track leaves room for a pipe
    let room = naves_core::water::passages::pipe_caps(
        &plan.network,
        &plan.levels,
        &plan.passages,
        &stands,
    );
    let air = naves_core::water::upper::deck_caps(&plan.network, &plan.levels, decks);
    for (reach, held) in plan.held.reaches.iter().chain(&room).chain(&air) {
        match caps.reaches.get_mut(reach) {
            Some(tops) => {
                for (top, held) in tops.iter_mut().zip(held) {
                    *top = top.min(*held);
                }
            }
            None => {
                caps.reaches.insert(reach.clone(), held.clone());
            }
        }
    }
    // a lake comes down for its own shore as well
    let shores =
        naves_core::water::pieces::natural_levels(base, &plan.network, &plan.levels, &stands);
    for (lake, level) in &shores {
        let cap = caps.lakes.entry(lake.clone()).or_insert(*level);
        *cap = cap.min(*level);
    }
    let (levels, findings) =
        naves_core::water::levels::water_levels_under(&plan.network, base, &caps);
    progress(&format!(
        "Water under the roads and the shores: {} reaches and {} lakes taken down",
        caps.reaches.len(),
        caps.lakes.len()
    ));
    plan.planes = naves_core::water::pieces::lake_planes_beside(
        base,
        &plan.network,
        &levels,
        catalog,
        &stands,
    );
    let first = std::mem::replace(&mut plan.levels, levels);
    plan.findings.retain(|f| f.rule != Rule::WaterwayUphill);
    plan.findings.extend(findings);
    // a ford keeps the bed of the first levels, which its road was brought down to
    let dry = plan.fords.iter().filter_map(|ford| {
        let over = ford.fallen_m(&first, &plan.levels);
        (over > FORD_TOL_M).then(|| Violation {
            rule: Rule::RoadInWater,
            at: ford.at,
            message: format!(
                "{FORD_MISS}: the water of {} came down {over:.2} m under it for another road ({})",
                ford.reach, ford.line
            ),
        })
    });
    plan.findings.extend(dry);
}

/// Gives `plan` what is built over its water, the `strips` of the roads and tracks and the `lots` on `base`, with the
/// `water_crossing_closed` findings: the culvert crossings whose bed lies too close under it for a pipe, with the height
/// that is missing and what is in the way.
fn build_over_water(
    plan: &mut WaterPlan,
    strips: &[RoadStrip],
    lots: &[AreaPatch],
    base: &Heightmap,
) {
    use naves_core::water::passages::{CROSSING_LOWER_MAX_M, Cause, closed};
    use naves_core::water::stands::{stands_of_lots, stands_of_strips};
    plan.stands = stands_of_strips(strips);
    plan.stands.extend(stands_of_lots(lots, base));
    let found: Vec<Violation> = closed(&plan.network, &plan.levels, &plan.passages, &plan.stands)
        .into_iter()
        .map(|found| {
            let crossing = &found.crossing;
            let what = if crossing.rail { "railway" } else { "road" };
            let why = match &found.cause {
                Cause::Lake(lake) => {
                    format!("the lake {lake} it flows into keeps the water at this height")
                }
                Cause::River(river) => {
                    format!("the larger water {river} it flows into keeps the water at this height")
                }
                Cause::Railway => format!(
                    "the water came down as far as it may ({CROSSING_LOWER_MAX_M:.0} m) and a railway keeps its height"
                ),
                Cause::Road => format!(
                    "the water came down as far as it may ({CROSSING_LOWER_MAX_M:.0} m) and the road cannot rise within its \
                     grade"
                ),
            };
            Violation {
                rule: Rule::WaterCrossingClosed,
                at: crossing.at,
                message: format!(
                    "The {what} {} leaves no room for a pipe on the bed of {}: {:.1} m of height are missing; {why}",
                    crossing.line, crossing.reach, found.missing_m
                ),
            }
        })
        .collect();
    plan.findings.extend(found);
}

/// Classifies the crossings of the roads of `graph` and the rails of `rails` with the water of `plan` (water plan Task
/// 7): the crossings and the fords the height solves read. `features` are the roads and rails of the map.
fn cross_water(
    plan: &mut WaterPlan,
    graph: &RoadGraph,
    rails: &naves_core::roadnet::Rails,
    features: &[Feature],
    cell_m: f64,
) {
    let _span = tracing::debug_span!("fn.cross_water").entered();
    let all: Vec<Feature> = features.iter().chain(&plan.features).cloned().collect();
    plan.crossings =
        naves_core::water::crossings::classify(graph, rails, &plan.network, &all, &plan.ford_ways);
    let tracks = tracks_per_stretch(features);
    let crossed = naves_core::water::crossings::Crossed {
        graph,
        rails,
        net: &plan.network,
        features: &all,
        tracks: &tracks,
        cell_m,
    };
    plan.fords = naves_core::water::crossings::fords(&plan.crossings, &crossed);
}

/// The fit of the bridges over the rivers that OpenStreetMap gives none (water plan Task 7): the pieces of `cut` over
/// water are fitted as a bridge of OpenStreetMap is, over the ground as the water will leave it. The bridges that were
/// there keep what they are, and so do those over dips and railways alone.
#[expect(
    clippy::too_many_arguments,
    reason = "what the fit of a bridge reads, and where its refusals go"
)]
fn fit_river_bridges(
    plan: &WaterPlan,
    cut: &naves_core::roadnet::WaterCut,
    rails: &naves_core::roadnet::Rails,
    catalog: &PieceCatalog,
    base: &Heightmap,
    water: &BridgeWater<'_>,
    levelled: &[Levelled],
    (rivers, refused): (
        &naves_core::water::bridges::RoadCuts,
        &mut Vec<naves_core::water::bridges::Refused>,
    ),
) -> (RoadGraph, Vec<BridgeFit>) {
    let _span = tracing::debug_span!("fn.fit_river_bridges").entered();
    if cut.over_water.is_empty() {
        return (cut.graph.clone(), Vec::new());
    }
    let ground = |p: (f64, f64)| f64::from(base.sample(p.0, p.1).height);
    let over = naves_core::water::bridges::OverWater::new(
        base,
        &plan.network,
        &plan.levels,
        plan.lake_depth_m,
        &plan.planes,
    );
    let (graph, fits) = fit_spanning_bridges(
        &cut.graph,
        &|site| over.choose(catalog, site),
        &ground,
        water,
        levelled,
        rails,
        &cut.over_water,
        &cut.dry,
    );
    refused.extend(naves_core::water::bridges::roads_without_opening(
        rivers, &graph, &fits,
    ));
    (graph, fits)
}

/// The lines of the bridge pieces that were laid: what a crossing of the water lies under.
struct Decks {
    road: Vec<naves_core::water::bridges::Deck>,
    rail: Vec<naves_core::water::bridges::Deck>,
}

fn built_decks(roads: &[PlacedRoad], rails: Option<&RailTrack>) -> Decks {
    let lines = |pieces: &mut dyn Iterator<Item = &PlacedRoad>| {
        pieces
            .filter(|p| p.kind == PlacedKind::Bridge)
            .map(|p| naves_core::water::bridges::Deck {
                stretch: p.slot.stretch.clone(),
                a: (p.start.x, p.start.y),
                b: (p.end.x, p.end.y),
                width: p.width,
            })
            .collect()
    };
    Decks {
        road: lines(&mut roads.iter()),
        rail: lines(
            &mut rails
                .into_iter()
                .flat_map(|track| track.chains.iter().flatten()),
        ),
    }
}

/// The spans the culverts, the fords and the causeways of `plan` take of its reaches. `graph` and `rails` are those
/// [`cross_water`] read; `decks` are the bridge pieces that were laid and `joined` the stretches each bridge is made
/// of, so that a crossing under a deck of its own line takes no span, and every river crossing without one that needed
/// a bridge is a causeway with its finding (`refused` says why).
#[expect(
    clippy::too_many_arguments,
    reason = "the lines the crossings were read on and what was built of them"
)]
fn take_spans(
    plan: &mut WaterPlan,
    graph: &RoadGraph,
    rails: &naves_core::roadnet::Rails,
    decks: &Decks,
    joined: &[Vec<String>],
    refused: &[naves_core::water::bridges::Refused],
    features: &[Feature],
    cell_m: f64,
    progress: &dyn Fn(&str),
) {
    let _span = tracing::debug_span!("fn.take_spans").entered();
    let all: Vec<Feature> = features.iter().chain(&plan.features).cloned().collect();
    let both = join_rails(graph, rails);
    let covered = |c: &naves_core::water::crossings::WaterCrossing| {
        let (lines, decks) = if c.rail {
            (&rails.stretches, &decks.rail)
        } else {
            (&graph.stretches, &decks.road)
        };
        lines.iter().find(|s| s.id == c.line).is_some_and(|s| {
            naves_core::water::bridges::crossing_covered(
                c,
                &s.points,
                &plan.network,
                cell_m,
                decks,
                joined,
                &naves_core::water::bridges::continued(&both, &s.id),
            )
        })
    };
    let tracks = tracks_per_stretch(features);
    let crossed = naves_core::water::crossings::Crossed {
        graph,
        rails,
        net: &plan.network,
        features: &all,
        tracks: &tracks,
        cell_m,
    };
    let taken = naves_core::water::crossings::leave_out(&plan.crossings, &crossed, &covered);
    let causeways = causeway_findings(&plan.crossings, refused, &covered);
    plan.findings.extend(causeways);
    plan.crossing_counts = CrossingsReport {
        road: CrossingCounts::of(&plan.crossings, false, &covered),
        rail: CrossingCounts::of(&plan.crossings, true, &covered),
    };
    progress(&crossing_report(&plan.crossings, &taken));
    plan.spans = taken.spans;
    plan.passages = taken.passages;
    plan.fords = taken.fords;
}

/// The water under every bridge of `graph` and the railways of `rails` (water plan Task 7).
fn water_under_decks(
    graph: &RoadGraph,
    rails: &naves_core::roadnet::Rails,
    water: &naves_core::water::beds::Water<'_>,
    catalog: &PieceCatalog,
) -> Vec<naves_core::water::bridges::WaterUnderDeck> {
    naves_core::water::bridges::under_bridges(&join_rails(graph, rails), water, &|stretch| {
        deck_thickness(catalog, stretch)
    })
}

/// [`water_under_decks`] as the road heights are solved over it: the upper course of a river comes down under its bridges
/// before the road goes up ([`naves_core::water::upper::give_way`]).
fn decks_the_water_gives_way_for(
    graph: &RoadGraph,
    rails: &naves_core::roadnet::Rails,
    water: &naves_core::water::beds::Water<'_>,
    catalog: &PieceCatalog,
) -> Vec<naves_core::water::bridges::WaterUnderDeck> {
    let mut decks = water_under_decks(graph, rails, water, catalog);
    naves_core::water::upper::give_way(water, &mut decks);
    decks
}

/// The bridges of `graph` and of the railways `rails` as they are built over the water of `plan`.
fn decks_over(
    plan: &WaterPlan,
    (graph, rails): (&RoadGraph, &naves_core::roadnet::Rails),
    (roads, strips): (&[PlacedRoad], &[RoadStrip]),
    track: Option<&RailTrack>,
    catalog: &PieceCatalog,
) -> Vec<naves_core::water::upper::DeckOver> {
    let decks = water_under_decks(graph, rails, &plan.water(), catalog);
    let rail_pieces: Vec<PlacedRoad> = track
        .map(|track| track.chains.iter().flatten().cloned().collect())
        .unwrap_or_default();
    let rail_strips = track.map_or(&[][..], |track| &track.strips);
    water_clearances(roads, strips, &decks)
        .into_iter()
        .chain(water_clearances(&rail_pieces, rail_strips, &decks))
        .map(|(station, reached)| {
            let underside_m = station.surface + reached;
            naves_core::water::upper::DeckOver {
                at: station.at,
                underside_m,
                road_m: underside_m + station.thickness,
            }
        })
        .collect()
}

/// The `water_clearance` findings of the bridges over water whose model's thickness is unknown.
fn unknown_deck_findings(
    graph: &RoadGraph,
    rails: &naves_core::roadnet::Rails,
    water: &naves_core::water::beds::Water<'_>,
    catalog: &PieceCatalog,
) -> Vec<Violation> {
    naves_core::water::bridges::unknown_decks(&join_rails(graph, rails), water, &|stretch| {
        deck_thickness(catalog, stretch)
    })
    .into_iter()
    .map(|(stretch, at)| Violation {
        rule: Rule::WaterClearance,
        at,
        message: format!(
            "the deck of bridge {stretch} stands over water, but how thick its model is, is not known: its room over \
             the water is not checked"
        ),
    })
    .collect()
}

/// The `water_clearance` findings: every bridge, of a road or a railway, whose deck stands less than
/// [`WATER_CLEARANCE_M`] over the water at some station, told once at its worst.
fn water_clearance_findings(
    waters: &[naves_core::water::bridges::WaterUnderDeck],
    roads: &[PlacedRoad],
    strips: &[RoadStrip],
    rails: Option<&RailTrack>,
) -> Vec<Violation> {
    let rail_pieces: Vec<PlacedRoad> = rails
        .map(|track| track.chains.iter().flatten().cloned().collect())
        .unwrap_or_default();
    let rail_strips = rails.map_or(&[][..], |track| &track.strips);
    let mut worst: BTreeMap<&str, (f64, &naves_core::water::bridges::WaterUnderDeck)> =
        BTreeMap::new();
    for (station, reached) in water_clearances(roads, strips, waters)
        .into_iter()
        .chain(water_clearances(&rail_pieces, rail_strips, waters))
    {
        let entry = worst
            .entry(station.stretch.as_str())
            .or_insert((reached, station));
        if reached < entry.0 {
            *entry = (reached, station);
        }
    }
    worst
        .into_iter()
        .filter(|(_, (reached, _))| {
            *reached < WATER_CLEARANCE_M - naves_core::profile::CLEARANCE_TOLERANCE_M
        })
        .map(|(stretch, (reached, station))| Violation {
            rule: Rule::WaterClearance,
            at: station.at,
            message: format!(
                "the deck of bridge {stretch} stands {reached:.2} m over the water under it, {WATER_CLEARANCE_M:.1} m \
                 are wanted{}",
                if station.rail {
                    " (a track keeps its height for the water)"
                } else {
                    ""
                }
            ),
        })
        .collect()
}

/// The findings of the river crossings that needed a bridge and have none: the road or the track goes over on its own
/// ground (a causeway).
fn causeway_findings(
    crossings: &[naves_core::water::crossings::WaterCrossing],
    refused: &[naves_core::water::bridges::Refused],
    covered: &dyn Fn(&naves_core::water::crossings::WaterCrossing) -> bool,
) -> Vec<Violation> {
    use naves_core::water::crossings::CrossingKind;
    crossings
        .iter()
        .filter(|c| c.kind == (CrossingKind::Bridge { added: true }) && !covered(c))
        .map(|c| {
            let why = refused.iter().find(|r| r.crossing == *c).map_or(
                "the bridge planned here could not be laid",
                |r| r.why.as_str(),
            );
            let (rule, what) = if c.rail {
                (Rule::RailBridgeNotBuilt, "railway")
            } else {
                (Rule::RoadOverWater, "road")
            };
            Violation {
                rule,
                at: c.at,
                message: format!(
                    "no bridge over the river {} for {what} {}: {why}; it goes over on a causeway and the water stops \
                     beside it",
                    c.reach, c.line
                ),
            }
        })
        .collect()
}

/// The progress line of the crossings: what there is of each kind, and the spans taken for them.
fn crossing_report(
    crossings: &[naves_core::water::crossings::WaterCrossing],
    taken: &naves_core::water::crossings::LeftOut,
) -> String {
    use naves_core::water::crossings::CrossingKind;
    let count = |rail: bool, kind: CrossingKind| {
        crossings
            .iter()
            .filter(|c| c.rail == rail && c.kind == kind)
            .count()
    };
    let of = |rail: bool| {
        format!(
            "{} bridge, {} added bridge, {} culvert, {} ford",
            count(rail, CrossingKind::Bridge { added: false }),
            count(rail, CrossingKind::Bridge { added: true }),
            count(rail, CrossingKind::Culvert),
            count(rail, CrossingKind::Ford)
        )
    };
    let spans: Vec<f64> = taken
        .spans
        .values()
        .flatten()
        .map(|s| s.to_m - s.from_m)
        .collect();
    format!(
        "Water crossings: road {}; rail {}; {} spans, the longest {:.0} m, {} cut off at the limit",
        of(false),
        of(true),
        spans.len(),
        spans.iter().copied().fold(0.0_f64, f64::max),
        taken.capped
    )
}

/// The moved lines of the water by reach id and its moved nodes by id, as [`FlowNetwork::with_lines`] takes them.
type WaterMaps = (BTreeMap<String, Vec<(f64, f64)>>, BTreeMap<i64, (f64, f64)>);

/// What the corridor step moved of the water: the reaches by their ids with their lines, and the nodes it moved.
type WaterMoves<'a> = (&'a [(String, Vec<(f64, f64)>)], &'a [(i64, (f64, f64))]);

/// What the corridor step moved of the water as the maps
/// [`FlowNetwork::with_lines`](FlowNetwork::with_lines) takes. A member of the step is a reach
/// by its id (water plan Task 5, ruling F5), so this is the one place the two meet.
fn water_line_map((lines, nodes): WaterMoves<'_>) -> WaterMaps {
    let _span = tracing::debug_span!("fn.water_line_map").entered();
    (
        lines.iter().cloned().collect(),
        nodes.iter().copied().collect(),
    )
}

/// The water's floor for the lines as they are placed (water plan Task 5, ruling 9): every road that lies in the bed of a
/// reach or in a lake is held at or above its bank top.
///
/// One tie every [`naves_core::corridor::TIE_STEP_M`] metres along the line, as the ties of two members are spaced. A rail
/// is not tied: rail heights stay the constants the rail stage gives them (the maintainer's rule), and a track that cannot
/// stand clear of a bed comes out of the ground the water holds against the track's own strips.
fn water_ties(
    graph: &RoadGraph,
    water: &naves_core::water::beds::Water<'_>,
    levels: &naves_core::water::levels::Levels,
    fords: &[naves_core::water::crossings::FordZone],
) -> Vec<naves_core::corridor::BankTie> {
    let _span = tracing::debug_span!("fn.water_ties").entered();
    let mut out: Vec<naves_core::corridor::BankTie> = Vec::new();
    for stretch in graph
        .stretches
        .iter()
        .filter(|stretch| !stretch.tunnel && !stretch.bridge)
    {
        // a tie at every place the road crosses a reach: the crossing is where the bed is in the road's way
        let mut places: Vec<(f64, f64, f64)> = water
            .crossings(&stretch.points)
            .into_iter()
            .map(|(at, bank_top)| (at.0, at.1, bank_top))
            .collect();
        // and one wherever the road runs inside the channel, up to the top of its banks: a road along a stream is held to
        // the bank top for as long as it is beside it (ruling I2)
        for p in points_along(&stretch.points, naves_core::corridor::TIE_STEP_M) {
            let Some((bank_top, _)) = water.channel_at(p) else {
                continue;
            };
            if places
                .iter()
                .any(|&(x, y, _)| (x - p.0).hypot(y - p.1) < naves_core::corridor::TIE_STEP_M / 2.0)
            {
                continue;
            }
            places.push((p.0, p.1, bank_top));
        }
        // a ford: the road goes through the water on its raised bed (water plan Task 7, ruling 7), so where it is in
        // the channel there is no bank top to stay above, and in the bed it is held to the bed's height
        places.retain(|&(x, y, _)| !fords.iter().any(|ford| ford.holds((x, y))));
        out.extend(ford_ties(stretch, levels, fords));
        for (x, y, bank_top) in places {
            out.push(naves_core::corridor::BankTie {
                at_a: (x, y),
                a: stretch.id.clone(),
                at_b: (x, y),
                b: naves_core::corridor::TieEnd::Fixed(bank_top),
                // the road may stand as high above the bank top as it likes and never below it: the band above is open
                below_m: 0.0,
                above_m: naves_core::water::beds::WATER_TIE_ABOVE_M,
                water: true,
                soft: false,
            });
        }
    }
    out
}

/// The ties of the stretch `stretch` in the fords: one every [`naves_core::corridor::TIE_STEP_M`] metres of it in the
/// water, to the height of the ford's bed, with no room above or below.
fn ford_ties(
    stretch: &naves_core::roadnet::Stretch,
    levels: &naves_core::water::levels::Levels,
    fords: &[naves_core::water::crossings::FordZone],
) -> Vec<naves_core::corridor::BankTie> {
    let mut out: Vec<naves_core::corridor::BankTie> = Vec::new();
    if fords.is_empty() {
        return out;
    }
    let tie = |p: (f64, f64), height: f64| naves_core::corridor::BankTie {
        at_a: p,
        a: stretch.id.clone(),
        at_b: p,
        b: naves_core::corridor::TieEnd::Fixed(height),
        below_m: 0.0,
        above_m: 0.0,
        water: true,
        soft: false,
    };
    for ford in fords {
        // the places of the stretch in the water of this ford, read finely: the bed of a stream is narrow
        let wet: Vec<(f64, f64)> = points_along(&stretch.points, 1.0)
            .into_iter()
            .filter(|&p| ford.wet(p))
            .collect();
        let mut last: Option<(f64, f64)> = None;
        for &p in &wet {
            if last.is_some_and(|q| {
                (q.0 - p.0).hypot(q.1 - p.1) < naves_core::corridor::TIE_STEP_M / 2.0
            }) {
                continue;
            }
            if let Some(height) = ford.floor(levels, p) {
                out.push(tie(p, height));
                last = Some(p);
            }
        }
    }
    out
}

/// How far a road may miss the bed of its ford before it is told, in metres.
const FORD_TOL_M: f64 = 0.25;

/// How far from the channel of a ford the road may stand in its water, in metres.
const FORD_SHORE_M: f64 = 2.0;

/// How a finding of a ford begins.
const FORD_MISS: &str = "the road cannot be brought to the bed of its ford";

/// What is to be told of a road that ends `over_m` above the bed of its ford: it keeps dry, and the water has no way through.
/// One that lies too deep is told by the water that stands on it ([`wet_findings`]).
fn ford_miss(over_m: f64) -> Option<String> {
    (over_m > FORD_TOL_M).then(|| format!("the road lies {over_m:.2} m above it"))
}

/// The findings of the bank ties: those of the fords as `road_in_water`, those of a track and a road as
/// [`bank_tie_findings`]. The road pieces in the wet part of a ford are no finding of `violations`. A road that stands under
/// the bank top of the water it was tied to is none either: where water lies on it, [`wet_findings`] says so.
fn split_ford_findings(
    banks: &[naves_core::corridor::BankExcess],
    fords: &[naves_core::water::crossings::FordZone],
    violations: &mut Vec<Violation>,
) -> Vec<Violation> {
    if !fords.is_empty() {
        violations
            .retain(|v| v.rule != Rule::RoadInWater || !fords.iter().any(|ford| ford.wet(v.at)));
    }
    let mut others: Vec<naves_core::corridor::BankExcess> = Vec::new();
    let mut found = Vec::new();
    for excess in banks {
        if !(excess.water && fords.iter().any(|ford| ford.holds(excess.at))) {
            others.push(excess.clone());
        } else if let Some(miss) = ford_miss(excess.over_m) {
            found.push(Violation {
                rule: Rule::RoadInWater,
                at: excess.at,
                message: format!(
                    "{FORD_MISS}: {miss} ({} at ({:.0}, {:.0}), which its own limits do not let it change)",
                    excess.a, excess.at.0, excess.at.1
                ),
            });
        }
    }
    let mut out = bank_tie_findings(&others);
    // the soft bands of the roads beside water are told once a stretch, where the road hangs high over them
    out.append(&mut water_beside_findings(&others));
    out.append(&mut found);
    out
}

/// The `road_in_water` and `rail_in_water` findings of a build with water: every stretch of a road or of a `track`, and
/// every lot, that lies under the water that is laid ([`naves_core::water::wet`]), measured on the finished ground. In a ford the road is in the water on
/// purpose, up to [`FORD_DEPTH_M`](naves_core::water::FORD_DEPTH_M) and [`FORD_TOL_M`].
fn wet_findings(
    roads: &Roads,
    track: &RailTrack,
    sheets: &naves_core::water::wet::Sheets<'_>,
    ground: &Heightmap,
) -> Vec<Violation> {
    use naves_core::water::wet::{wet_lots, wet_runs};
    let _span = tracing::debug_span!("fn.wet_findings").entered();
    let fords = roads
        .water
        .as_ref()
        .map_or(&[][..], |plan| plan.fords.as_slice());
    let spared = |p: (f64, f64)| {
        if fords.iter().any(|ford| ford.holds_within(p, FORD_SHORE_M)) {
            naves_core::water::FORD_DEPTH_M + FORD_TOL_M
        } else {
            0.0
        }
    };
    let height = |p: (f64, f64)| ground.sample_game(p.0, p.1);
    let strips = &roads.profiles.strips;
    let mut out: Vec<Violation> = wet_runs(strips, sheets, &height, &spared)
        .into_iter()
        .map(|run| {
            let road = strips
                .get(run.strip)
                .and_then(|strip| strip.slots.get(run.segment))
                .and_then(|&slot| roads.net.roads.get(slot))
                .map_or("", |road| road.slot.stretch.as_str());
            Violation {
                rule: Rule::RoadInWater,
                at: run.at,
                message: format!(
                    "The road {road} lies under the water of {} over {:.0} m, {:.2} m deep at the worst place",
                    run.water,
                    run.length_m.max(1.0),
                    run.depth_m
                ),
            }
        })
        .collect();
    // a track is no ford, so no water is spared on its bed
    let beds = track.bed_strips(&track.strips, true);
    let stretches = track.bed_stretches();
    out.extend(
            wet_runs(&beds, sheets, &height, &|_| 0.0)
                .into_iter()
                .map(|run| {
                    let stretch = beds
                        .get(run.strip)
                        .and_then(|strip| strip.slots.get(run.segment))
                        .and_then(|&slot| stretches.get(slot))
                        .map_or("", String::as_str);
                    Violation {
                        rule: Rule::RailInWater,
                        at: run.at,
                        message: format!(
                            "The railway {stretch} lies under the water of {} over {:.0} m, {:.2} m deep at the worst place",
                            run.water,
                            run.length_m.max(1.0),
                            run.depth_m
                        ),
                    }
                }),
        );
    if let Some(lots) = roads.net.lots.as_ref() {
        out.extend(
            wet_lots(&lots.surfaces, sheets, &height)
                .into_iter()
                .map(|lot| Violation {
                    rule: Rule::RoadInWater,
                    at: lot.at,
                    message: format!(
                        "The lot {} lies under the water of {} over {:.0} m2, {:.2} m deep at the worst place",
                        lots.surfaces
                            .get(lot.surface)
                            .map_or_else(String::new, |surface| surface.members.join(", ")),
                        lot.water,
                        lot.area_m2,
                        lot.depth_m
                    ),
                }),
        );
    }
    out
}

/// The stretches of the roads of `roads` with the water of `sheets` standing beside and above them, over the finished
/// `ground` ([`naves_core::water::beside::high_runs`]). The water of a ford is on its road on purpose.
fn high_water(
    roads: &Roads,
    sheets: &[naves_core::water::wet::WaterSheet],
    ground: &Heightmap,
) -> Vec<naves_core::water::beside::HighRun> {
    let fords = roads
        .water
        .as_ref()
        .map_or(&[][..], |plan| plan.fords.as_slice());
    naves_core::water::beside::high_runs(
        &roads.profiles.strips,
        &naves_core::water::wet::Sheets::of(sheets),
        &|p| ground.sample_game(p.0, p.1),
        &|p| fords.iter().any(|ford| ford.holds_within(p, FORD_SHORE_M)),
        f64::from(ground.cell_m),
    )
}

/// How many times the water is laid again without what stands high beside a road: the pieces that take its place are cut
/// anew, and one of them may reach beside the road too.
const HIGH_WATER_PASSES: usize = 8;

/// How many times the stretches that are left out grow where the water beside them ends in the air, each time by
/// [`naves_core::water::beside::OPEN_END_STEP_M`].
const OPEN_END_PASSES: usize = 5;

/// How near another a stretch of a road with high water lies that is told with it, in metres.
const SAME_PLACE_M: f64 = 30.0;

/// The water of `plan` as `lay` makes it for the `spans` it is given, without the stretches that would stand beside a road and
/// above it with no bank between, nor what would end in the air beside a stretch that is left out: they are added to
/// `spans`, and the stretches of the roads that had such water to `told`.
fn lay_beside_roads(
    roads: &Roads,
    plan: &WaterPlan,
    ground: &Heightmap,
    lay: &dyn Fn(&naves_core::water::crossings::Spans) -> naves_core::water::pieces::Surfaces,
    stop: &Stop,
    spans: &mut naves_core::water::crossings::Spans,
    told: &mut Vec<naves_core::water::beside::HighRun>,
) -> naves_core::water::pieces::Surfaces {
    let _span = tracing::debug_span!("stage.water_beside_roads").entered();
    let mut surfaces = lay(spans);
    let mut open_ends = 0;
    for _ in 0..HIGH_WATER_PASSES + OPEN_END_PASSES {
        if stop.asked() {
            break;
        }
        let runs = high_water(roads, &surfaces.sheets, ground);
        let more = naves_core::water::beside::left_out_beside(&plan.network, spans, &runs);
        let more = more.or_else(|| {
            let height = |p: naves_core::corridor::Pt| ground.sample_game(p.0, p.1);
            open_ends += 1;
            (open_ends <= OPEN_END_PASSES)
                .then(|| {
                    naves_core::water::beside::left_out_open_ends(
                        &plan.network,
                        spans,
                        &surfaces.sheets,
                        &height,
                    )
                })
                .flatten()
        });
        let Some(more) = more else {
            break;
        };
        for run in runs {
            // the rest of a place the pass before has told
            let again = told.iter().any(|have| {
                have.strip == run.strip
                    && have.water == run.water
                    && (have.at.0 - run.at.0).hypot(have.at.1 - run.at.1) <= SAME_PLACE_M
            });
            if !again && plan.network.reaches.iter().any(|r| r.id == run.water) {
                told.push(run);
            }
        }
        *spans = more;
        surfaces = lay(spans);
    }
    surfaces
}

/// The water that can be seen of `plan` on the finished `ground`, as `lay` makes it for the spans and the planes of the
/// lakes it is given, and what is left out of it: the stretches beside a road ([`lay_beside_roads`]), and the `ponds`
/// whose edge would hang ([`hanging_lakes`]). The streams at such a pond are laid again without it, or their water would
/// climb to the rim of a dry hollow.
fn lay_water(
    roads: &Roads,
    plan: &WaterPlan,
    mut ponds: BTreeSet<&str>,
    ground: &Heightmap,
    lay: &dyn Fn(
        &naves_core::water::crossings::Spans,
        &naves_core::water::pieces::LakePlanes,
    ) -> naves_core::water::pieces::Surfaces,
    stop: &Stop,
    progress: &dyn Fn(&str),
) -> (naves_core::water::pieces::Surfaces, Vec<Violation>) {
    let mut spans = plan.spans.clone();
    let mut planes = plan.planes.clone();
    let mut told: Vec<naves_core::water::beside::HighRun> = Vec::new();
    let mut findings: Vec<Violation> = Vec::new();
    // every round but the last takes a pond out
    let surfaces = loop {
        let surfaces = lay_beside_roads(
            roads,
            plan,
            ground,
            &|spans| lay(spans, &planes),
            stop,
            &mut spans,
            &mut told,
        );
        let dry = hanging_lakes(&surfaces.sheets, &ponds, ground);
        if dry.is_empty() || stop.asked() {
            break surfaces;
        }
        ponds.retain(|pond| !dry.contains_key(*pond));
        planes.planes.retain(|plane| !dry.contains_key(&plane.lake));
        findings.extend(dry.values().map(hanging_lake_finding));
    };
    if !told.is_empty() {
        progress(&format!(
            "Water left out beside a road below it: {} stretches",
            told.len()
        ));
    }
    findings.extend(told.iter().map(|run| high_water_finding(roads, run, true)));
    findings.extend(high_water_findings(
        roads,
        &surfaces.sheets,
        ground,
        progress,
    ));
    (surfaces, findings)
}

/// Leads the rivers of `water` through the places where the ground of the roads closes them
/// ([`naves_core::water::openings`]), but not through the bed of a track, a lot or the ground the user shaped (`by_hand`).
fn open_rivers(
    water: &WaterPlan,
    (roads, track, lots): (&[RoadStrip], Option<&RailTrack>, &[AreaPatch]),
    (decks, slab): (&[BridgeSpan], Option<&naves_core::catalog::Slab>),
    by_hand: &[bool],
    ground: &mut Heightmap,
    progress: &dyn Fn(&str),
) -> naves_core::water::openings::Opened {
    let _span = tracing::debug_span!("fn.open_rivers").entered();
    let rails = track.map_or_else(Vec::new, |track| track.bed_strips(&track.strips, true));
    let built = naves_core::water::openings::Built {
        roads,
        rails: &rails,
        decks,
        slab,
    };
    // a lot is as level as the vertices of every cell it touches
    let in_lots = naves_core::conform::footprint(ground, &[], lots, f64::from(ground.cell_m));
    let is = |flags: &[bool], vertex: usize| flags.get(vertex).copied().unwrap_or(false);
    let held = |vertex: usize| is(by_hand, vertex) || is(&in_lots, vertex);
    let opened = naves_core::water::openings::open_rivers(
        ground,
        &water.network,
        &water.levels,
        &water.bridged(),
        &built,
        &held,
    );
    progress(&format!(
        "Rivers led through the ground of the roads: {} vertices dug, {} slabs under the roads before short decks",
        opened.dug.len(),
        opened.aprons.len()
    ));
    opened
}

/// Digs the thin land between the waters of the rivers of `network` ([`naves_core::water::islands`]), but not beside what is
/// `built` and not where `by_hand` has the ground the user shaped (one flag per vertex).
fn dig_river_islands(
    network: &FlowNetwork,
    laid: &[naves_core::water::wet::WaterSheet],
    built: &[naves_core::water::pieces::Carriageway],
    by_hand: &[bool],
    ground: &mut Heightmap,
    progress: &dyn Fn(&str),
) {
    let _span = tracing::debug_span!("fn.dig_river_islands").entered();
    let rivers: BTreeSet<&str> = network
        .reaches
        .iter()
        .filter(|reach| reach.class == naves_core::corridor::WaterClass::River)
        .map(|reach| reach.id.as_str())
        .collect();
    let sheets: Vec<_> = laid
        .iter()
        .filter(|sheet| rivers.contains(sheet.water.as_str()))
        .cloned()
        .collect();
    // the vertices that shape a road, as the beds leave them to it
    let beside = f64::from(ground.cell_m);
    let held = |vertex: usize, p: (f64, f64)| {
        by_hand.get(vertex).copied().unwrap_or(false)
            || built
                .iter()
                .any(|one| (one.at.0 - p.0).hypot(one.at.1 - p.1) <= one.half_m + beside)
    };
    let dug = naves_core::water::islands::dig_islands(ground, &sheets, &held);
    progress(&format!(
        "Islands in the rivers: {} vertices dug",
        dug.len()
    ));
}

/// The ground of `after` that the user shaped by hand, one flag per vertex: what an edit of the *Ground* stage made
/// (`base`) of the elevation data `dem` and no road or bed changed since (`before`), and what the edits of the *Finish* stage
/// and the pads of placed models changed after that.
fn shaped_by_hand(
    dem: &Heightmap,
    base: &Heightmap,
    before: &Heightmap,
    after: &Heightmap,
) -> Vec<bool> {
    let ground = dem.h.iter().zip(&base.h);
    let finish = before.h.iter().zip(&after.h);
    ground
        .zip(finish)
        .map(|((dem, base), (before, after))| {
            (dem.to_bits() != base.to_bits() && base.to_bits() == before.to_bits())
                || before.to_bits() != after.to_bits()
        })
        .collect()
}

/// The finding of the water that stands beside a road and above it: that it is `left_out` there, or that it is still there.
fn high_water_finding(
    roads: &Roads,
    run: &naves_core::water::beside::HighRun,
    left_out: bool,
) -> Violation {
    let road = roads
        .profiles
        .strips
        .get(run.strip)
        .and_then(|strip| strip.slots.get(run.segment))
        .and_then(|&slot| roads.net.roads.get(slot))
        .map_or("", |road| road.slot.stretch.as_str());
    let (water, over, length) = (&run.water, run.over_m, run.length_m.max(1.0));
    Violation {
        rule: Rule::WaterAboveRoad,
        at: run.at,
        message: if left_out {
            format!(
                "The water of {water} would stand beside the road {road} and up to {over:.2} m above it over {length:.0} m, \
                 with no room for a bank between them, and is left out there"
            )
        } else {
            format!(
                "The water of {water} stands beside the road {road} and up to {over:.2} m above it over {length:.0} m, with \
                 no bank between them"
            )
        },
    }
}

/// The [`Rule::WaterAboveRoad`] findings of the water of `sheets` that was laid.
fn high_water_findings(
    roads: &Roads,
    sheets: &[naves_core::water::wet::WaterSheet],
    ground: &Heightmap,
    progress: &dyn Fn(&str),
) -> Vec<Violation> {
    let _span = tracing::debug_span!("fn.high_water_findings").entered();
    let runs = high_water(roads, sheets, ground);
    let metres = |over: f64| -> f64 {
        runs.iter()
            .filter(|run| run.over_m > over)
            .fold(0.0, |sum, run| sum + run.length_m)
    };
    progress(&format!(
        "Water above a road beside it: {} stretches, {:.0} m, of them {:.0} m in stretches over 1 m high",
        runs.len(),
        metres(0.0),
        metres(1.0)
    ));
    runs.iter()
        .map(|run| high_water_finding(roads, run, false))
        .collect()
}

/// The stretches of the edges of the `lakes` that hang over the finished `ground`.
fn lake_edges_in_the_air(
    sheets: &[naves_core::water::wet::WaterSheet],
    lakes: &BTreeSet<&str>,
    ground: &Heightmap,
) -> Vec<naves_core::water::beside::HangingEdge> {
    let far = f64::from(ground.size.saturating_sub(1)) * f64::from(ground.cell_m);
    naves_core::water::beside::hanging_edges(sheets, &|water| lakes.contains(water), &|p| {
        // a lake that goes on over the edge of the map has no ground there
        if (0.0..=far).contains(&p.0) && (0.0..=far).contains(&p.1) {
            ground.sample_game(p.0, p.1)
        } else {
            f64::NAN
        }
    })
}

/// How far the edge of a pond may hang over the finished ground before the pond is left dry, in metres. Its shore was closed
/// when it was planned, but the bed of a stream or a road that was built since can have opened it.
const LAKE_HANGS_M: f64 = 0.5;

/// What a pond is, in square metres on the map: a larger lake keeps its water, and the edge is told as a leak.
const POND_M2: f64 = 1000.0;

/// The `lakes` whose edge hangs more than [`LAKE_HANGS_M`] over the finished `ground`, each with the worst place of it.
fn hanging_lakes(
    sheets: &[naves_core::water::wet::WaterSheet],
    lakes: &BTreeSet<&str>,
    ground: &Heightmap,
) -> BTreeMap<String, naves_core::water::beside::HangingEdge> {
    let mut worst: BTreeMap<String, naves_core::water::beside::HangingEdge> = BTreeMap::new();
    for edge in lake_edges_in_the_air(sheets, lakes, ground) {
        if edge.hang_m > LAKE_HANGS_M
            && worst
                .get(&edge.lake)
                .is_none_or(|have| edge.hang_m > have.hang_m)
        {
            worst.insert(edge.lake.clone(), edge);
        }
    }
    worst
}

/// The finding of a lake that gets no water because its `edge` would hang.
fn hanging_lake_finding(edge: &naves_core::water::beside::HangingEdge) -> Violation {
    Violation {
        rule: Rule::LakeLeftOut,
        at: edge.at,
        message: format!(
            "the lake {} gets no water: what is built and dug beside it leaves its edge {:.1} m in the air",
            edge.lake, edge.hang_m
        ),
    }
}

/// The `water_leak` findings of the edges of the lakes that hang over the finished ground
/// ([`naves_core::water::beside::hanging_edges`]): one per lake at its worst place, for a lake `told` has none of.
fn hanging_lake_findings(
    roads: &Roads,
    sheets: &[naves_core::water::wet::WaterSheet],
    ground: &Heightmap,
    told: &[Violation],
    progress: &dyn Fn(&str),
) -> Vec<Violation> {
    let _span = tracing::debug_span!("fn.hanging_lake_findings").entered();
    let Some(plan) = roads.water.as_ref() else {
        return Vec::new();
    };
    let lakes: BTreeSet<&str> = plan.network.lakes.iter().map(|l| l.id.as_str()).collect();
    let edges = lake_edges_in_the_air(sheets, &lakes, ground);
    // each lake's metres and its worst place
    let mut worst: BTreeMap<&str, (f64, &naves_core::water::beside::HangingEdge)> = BTreeMap::new();
    for edge in &edges {
        let entry = worst.entry(edge.lake.as_str()).or_insert((0.0, edge));
        entry.0 += edge.length_m;
        if edge.hang_m > entry.1.hang_m {
            entry.1 = edge;
        }
    }
    let laid: BTreeSet<&str> = sheets
        .iter()
        .map(|sheet| sheet.water.as_str())
        .filter(|water| lakes.contains(water))
        .collect();
    progress(&format!(
        "Lakes: {} of {} with water, {} with an edge that hangs, over {:.0} m",
        laid.len(),
        lakes.len(),
        worst.len(),
        worst.values().fold(0.0, |sum, (metres, _)| sum + metres)
    ));
    worst
        .into_iter()
        .filter(|(lake, _)| {
            let named = format!("the water of lake {lake} ");
            !told
                .iter()
                .chain(&plan.findings)
                .any(|v| v.rule == Rule::WaterLeak && v.message.starts_with(&named))
        })
        .map(|(lake, (metres, edge))| Violation {
            rule: Rule::WaterLeak,
            at: edge.at,
            message: format!(
                "the edge of lake {lake} hangs over the ground along {metres:.0} m, {:.2} m high at the worst place",
                edge.hang_m
            ),
        })
        .collect()
}

/// The preset of the slabs under a road before the end of a deck.
const APRON_PRESET: &str = "apron";

/// How far the model of `slab` is turned from the heading of the road it lies along.
fn slab_turn(slab: &naves_core::catalog::Slab) -> f64 {
    if slab.along_x {
        std::f64::consts::FRAC_PI_2
    } else {
        0.0
    }
}

/// The slabs that carry a road before the end of a deck ([`naves_core::water::openings`]), each with its height and the number
/// of its apron: as many side by side as the deck is wide.
fn apron_objects(
    aprons: &[BridgeSpan],
    slab: &naves_core::catalog::Slab,
) -> Vec<(PlacedObject, f64, usize)> {
    let mut slots: BTreeMap<&str, u32> = BTreeMap::new();
    let mut out = Vec::new();
    for (index, apron) in aprons.iter().enumerate() {
        let width = 2.0 * apron.shape.deck_half_width;
        let heading = (apron.second.0 - apron.first.0).atan2(apron.second.1 - apron.first.1);
        let slot = slots.entry(apron.stretch.as_str()).or_default();
        // the first lies along the left edge, and the last one ends at the right one
        let mut left = width / 2.0;
        while left > -width / 2.0 + 0.01 {
            let across = (left - slab.across / 2.0).max((slab.across - width) / 2.0);
            left -= slab.across;
            let Some(at) = apron.point(apron.length() / 2.0, across) else {
                break;
            };
            out.push((
                PlacedObject {
                    id: Some(ObjectId {
                        feature: apron.stretch.clone(),
                        preset: APRON_PRESET.to_owned(),
                        slot: *slot,
                    }),
                    model: slab.model.clone(),
                    x: at.0,
                    y: at.1,
                    yaw: heading + slab_turn(slab),
                    scale: 1.0,
                },
                panel_object_height(apron.deck_at(0.0), 1.0),
                index,
            ));
            *slot = slot.saturating_add(1);
        }
    }
    out
}

/// What still carries the road before the decks once the user has edited the slabs.
#[derive(Default)]
struct Carrying {
    /// The aprons whose slabs lie as they were laid, and each slab that is left of the others, where it lies now.
    spans: Vec<BridgeSpan>,
    /// The places the slabs are gone from, each as the slab that lay there.
    gaps: Vec<BridgeSpan>,
}

impl Carrying {
    /// Of the `slabs` of `aprons` ([`apron_objects`]), whose objects are now the ones of `placed`.
    fn of(
        aprons: &[BridgeSpan],
        slab: &naves_core::catalog::Slab,
        slabs: &[(PlacedObject, f64, usize)],
        placed: &[PlacedObject],
    ) -> Carrying {
        let mut carrying = Carrying {
            spans: Vec::new(),
            gaps: Vec::new(),
        };
        let now: BTreeMap<&ObjectId, &PlacedObject> = placed
            .iter()
            .filter_map(|object| Some((object.id.as_ref()?, object)))
            .collect();
        for (index, apron) in aprons.iter().enumerate() {
            let of_it: Vec<(&PlacedObject, Option<&PlacedObject>)> = slabs
                .iter()
                .filter(|(.., of)| *of == index)
                .map(|(laid, ..)| (laid, laid.id.as_ref().and_then(|id| now.get(id).copied())))
                .collect();
            if of_it.iter().all(|(laid, left)| *left == Some(*laid)) {
                carrying.spans.push(apron.clone());
                continue;
            }
            // the part of the apron that one slab is; another model carries nothing that is known
            let part = |object: &PlacedObject| {
                let (sin, cos) = (object.yaw - slab_turn(slab)).sin_cos();
                let half = slab.along / 2.0;
                let mut span = apron.clone();
                (span.first.0, span.first.1) = (object.x - sin * half, object.y - cos * half);
                (span.second.0, span.second.1) = (object.x + sin * half, object.y + cos * half);
                span.shape.deck_half_width = slab.across / 2.0;
                span
            };
            let left = of_it.iter().filter_map(|(_, left)| *left);
            let left: Vec<BridgeSpan> = left
                .filter(|object| object.model == slab.model)
                .map(part)
                .collect();
            // a slab that was only pushed a little still lies over its place
            let covered = |at: (f64, f64)| {
                left.iter().any(|span| {
                    span.locate(at).is_some_and(|(along, across)| {
                        (0.0..=span.length()).contains(&along)
                            && across.abs() <= span.shape.deck_half_width
                    })
                })
            };
            let gone = of_it.iter().filter(|(laid, _)| !covered((laid.x, laid.y)));
            carrying.gaps.extend(gone.map(|(laid, _)| part(laid)));
            carrying.spans.extend(left);
        }
        carrying
    }

    /// Whether the ground at `p` can be seen by a road over a gap, on a terrain with cells of `cell_m`.
    fn is_open(&self, p: (f64, f64), cell_m: f64) -> bool {
        self.gaps.iter().any(|gap| {
            gap.locate(p).is_some_and(|(along, across)| {
                (-cell_m..=gap.length() + cell_m).contains(&along)
                    && across.abs() <= gap.shape.deck_half_width + cell_m
            })
        })
    }
}

/// What the build lays last, the pipes and the slabs, with the user's edits of them.
struct LaidLast {
    /// The objects with the heights they stand at.
    placed: Vec<(PlacedObject, f64)>,
    /// The edits that found no object.
    orphans: Vec<naves_core::objects::OrphanedEdit>,
    /// The ids of the edits that took one.
    applied: Vec<ObjectId>,
}

/// Applies `edits` to the `laid` objects. One that is moved, turned or replaced stays at its height, as a bridge and a track do:
/// a pipe lies in the ground and a slab over a hole, so the ground does not say how high. An edit that found no object stands on the
/// `ground`.
fn edit_laid_last(
    laid: Vec<(PlacedObject, f64)>,
    edits: Vec<PinnedEdit>,
    ground: &Heightmap,
) -> LaidLast {
    if edits.is_empty() {
        return LaidLast {
            placed: laid,
            orphans: Vec::new(),
            applied: Vec::new(),
        };
    }
    let mut heights: BTreeMap<ObjectId, f64> = BTreeMap::new();
    let mut generated = Vec::with_capacity(laid.len());
    for (object, height) in laid {
        let Some(id) = object.id else { continue };
        heights.insert(id.clone(), height);
        generated.push(GeneratedObject {
            id,
            model: object.model,
            x: object.x,
            y: object.y,
            yaw: object.yaw,
            scale: object.scale,
        });
    }
    let (placed, orphans, applied) = apply_overrides(&generated, &Overrides { edits });
    let placed = placed
        .into_iter()
        .map(|object| {
            let height = object.id.as_ref().and_then(|id| heights.get(id).copied());
            let height =
                height.unwrap_or_else(|| f64::from(ground.sample(object.x, object.y).height));
            (object, height)
        })
        .collect();
    LaidLast {
        placed,
        orphans,
        applied,
    }
}

/// What the rows of pipes are laid for, and what they lie under.
struct PipedWater {
    passages: Vec<naves_core::water::crossings::Passage>,
    spans: naves_core::water::crossings::Spans,
    stands: Vec<naves_core::water::stands::Stand>,
}

/// The passages of the `plan` of `roads`, and with them the bridges over the upper course of a river whose ground is still
/// `closed`: their deck is too short for an opening on this terrain, and the water goes through pipes under it.
fn piped_water(
    (roads, track): (&Roads, &RailTrack),
    plan: &WaterPlan,
    catalog: &PieceCatalog,
    closed: &[naves_core::water::openings::Closed],
) -> PipedWater {
    let under_bridges =
        naves_core::water::upper::closed_passages(&plan.network, &plan.crossings, closed);
    let mut piped = PipedWater {
        passages: plan.passages.clone(),
        spans: plan.spans.clone(),
        stands: plan.stands.clone(),
    };
    if under_bridges.is_empty() {
        return piped;
    }
    for part in under_bridges.iter().flat_map(|passage| &passage.parts) {
        let spans = piped.spans.entry(part.reach.clone()).or_default();
        spans.push(naves_core::water::crossings::ReachSpan::left_out(
            part.from_m,
            part.to_m,
        ));
        spans.sort_by(|a, b| a.from_m.total_cmp(&b.from_m));
    }
    piped.passages.extend(under_bridges);
    piped
        .stands
        .extend(decks_over_pipes((roads, track), plan, catalog));
    piped
}

/// How far to either side of a place under a deck the deck lies over a pipe, in metres.
const DECK_HALF_M: f64 = 4.0;

/// The bridges of `roads` and of their railways over the water of `plan` as what the pipes lie under: a pipe ends below the deck.
fn decks_over_pipes(
    (roads, track): (&Roads, &RailTrack),
    plan: &WaterPlan,
    catalog: &PieceCatalog,
) -> Vec<naves_core::water::stands::Stand> {
    decks_over(
        plan,
        (&roads.graph, &track.rails),
        (&roads.net.roads, &roads.profiles.strips),
        Some(track),
        catalog,
    )
    .into_iter()
    .map(|deck| naves_core::water::stands::Stand {
        at: deck.at,
        // the cover a pipe keeps under a road is not needed under a deck
        height_m: deck.underside_m + naves_core::bridgekind::COVER_M,
        half_m: DECK_HALF_M,
        heading: None,
    })
    .collect()
}

/// Whether the reach `id` of the `plan` is a river.
fn is_river(plan: &WaterPlan, id: &str) -> bool {
    let reach = plan.network.reaches.iter().find(|reach| reach.id == id);
    reach.is_some_and(|reach| reach.class == naves_core::corridor::WaterClass::River)
}

/// The stretches of more than [`CLOSED_TOLD_M`] where the `ground` closes a river of the `plan`, or the upper course of one
/// under a bridge, so that nothing of the `water` is seen.
fn closed_waters(
    plan: &WaterPlan,
    water: &naves_core::water::wet::Sheets<'_>,
    ground: &Heightmap,
) -> Vec<naves_core::water::openings::Closed> {
    let extent = f64::from(ground.size.saturating_sub(1)) * f64::from(ground.cell_m);
    let mut closed = naves_core::water::openings::closed_rivers(
        &plan.network,
        &plan.levels,
        &plan.bridged(),
        extent,
        &|p, _| {
            water
                .at(p)
                .is_some_and(|(surface, _)| surface > ground.sample_game(p.0, p.1))
        },
    );
    closed.retain(|place| place.to_m - place.from_m > CLOSED_TOLD_M);
    closed
}

/// The rows of pipes that lead the water of the plan of `roads` under its roads and tracks
/// ([`naves_core::water::pipes`]) on the finished `ground`; `sheets` is the water that is laid, and `track` the railways,
/// which the build has taken out of `roads` by then.
fn water_pipes(
    (roads, track): (&Roads, &RailTrack),
    sheets: &[naves_core::water::wet::WaterSheet],
    ground: &Heightmap,
) -> naves_core::water::pipes::Rows {
    let (Some(plan), Some(catalog)) = (roads.water.as_ref(), roads.catalog.as_ref()) else {
        return naves_core::water::pipes::Rows::default();
    };
    let Some(pipe) = catalog.pipe() else {
        return naves_core::water::pipes::Rows::default();
    };
    let water = naves_core::water::wet::Sheets::of(sheets);
    let piped = piped_water(
        (roads, track),
        plan,
        catalog,
        &closed_waters(plan, &water, ground),
    );
    naves_core::water::pipes::pipe_rows(
        &plan.network,
        &plan.levels,
        &piped.passages,
        &piped.spans,
        pipe,
        &naves_core::water::stands::Built::of(&piped.stands),
        &|p| ground.sample_game(p.0, p.1),
        &|p| {
            water
                .at(p)
                .is_some_and(|(surface, _)| surface > ground.sample_game(p.0, p.1))
        },
    )
}

/// The bridges among `fits` that the water of `plan` does not go under in a row of pipes of its own: the others get the
/// pipes the bridge was fitted with.
fn culverts_without_water(
    fits: &[naves_core::bridgekind::BridgeFit],
    plan: Option<&WaterPlan>,
) -> Vec<naves_core::bridgekind::BridgeFit> {
    let crossed: BTreeSet<&str> = plan
        .into_iter()
        .flat_map(|plan| &plan.passages)
        .map(|passage| passage.crossing.line.as_str())
        .collect();
    fits.iter()
        .filter(|fit| {
            let mut names = fit.stretches.iter().chain([&fit.stretch]);
            !names.any(|name| crossed.contains(name.as_str()))
        })
        .cloned()
        .collect()
}

/// How long a stretch of a river without water has to be to be told and to get pipes, in metres: less is a narrow place.
const CLOSED_TOLD_M: f64 = 2.0;

/// The pipes where the water of the streams and rivers runs into the ground of a road and out again
/// ([`naves_core::water::mouths`]) on the finished `ground`, beside the `culverts` that are laid already, and the places
/// where the ground closes a river over more than [`CLOSED_TOLD_M`]. `sheets` is the water that is laid and `taken` the parts
/// of the water that go through a row of pipes.
fn water_mouths(
    roads: &Roads,
    sheets: &[naves_core::water::wet::WaterSheet],
    taken: &[naves_core::water::crossings::Part],
    culverts: &[naves_core::culvert::PlacedPipe],
    ground: &Heightmap,
) -> (
    Vec<naves_core::culvert::PlacedPipe>,
    Vec<naves_core::water::openings::Closed>,
) {
    use naves_core::corridor::WaterClass;
    use naves_core::water::crossings::ReachSpan;
    let _span = tracing::debug_span!("fn.water_mouths").entered();
    let Some(plan) = roads.water.as_ref() else {
        return (Vec::new(), Vec::new());
    };
    let water = naves_core::water::wet::Sheets::of(sheets);
    let seen = |p: (f64, f64)| {
        water
            .at(p)
            .is_some_and(|(surface, _)| surface > ground.sample_game(p.0, p.1))
    };
    let mut closed = closed_waters(plan, &water, ground);
    // what goes through pipes under a bridge goes on
    closed.retain(|place| {
        is_river(plan, &place.reach)
            || !taken.iter().any(|part| {
                part.reach == place.reach && part.from_m < place.to_m && part.to_m > place.from_m
            })
    });
    // a river runs into the ground where it is closed, whatever its crossings take
    let mut spans = plan.spans.clone();
    for reach in &plan.network.reaches {
        if reach.class == WaterClass::River {
            spans.remove(&reach.id);
        }
    }
    for place in &closed {
        spans
            .entry(place.reach.clone())
            .or_default()
            .push(ReachSpan::left_out(place.from_m, place.to_m));
    }
    for part in taken {
        if let Some(spans) = spans.get_mut(&part.reach) {
            spans.retain(|span| span.to_m < part.from_m || span.from_m > part.to_m);
        }
    }
    let laid: Vec<(f64, f64)> = culverts.iter().map(|p| (p.object.x, p.object.y)).collect();
    let pipes = roads
        .catalog
        .as_ref()
        .and_then(|catalog| catalog.pipe())
        .map_or_else(Vec::new, |pipe| {
            naves_core::water::mouths::pipe_mouths(
                &plan.network,
                &plan.levels,
                &spans,
                pipe,
                &|p| ground.sample_game(p.0, p.1),
                &seen,
                &laid,
            )
        });
    (pipes, closed)
}

/// The `river_closed` findings of the `closed` places, with what is left of the pipes of the mouths and
/// of the rows under the roads among the `placed` objects.
fn closed_water_findings(
    closed: &[naves_core::water::openings::Closed],
    placed: &[PlacedObject],
) -> Vec<Violation> {
    // each pipe with how far outside the closed stretch it may lie: one of a row under a road lies on it
    let pipes: Vec<(&PlacedObject, f64)> = placed
        .iter()
        .filter_map(|object| {
            let id = object.id.as_ref()?;
            let mouth = id.feature.starts_with("mouth/");
            (id.preset == naves_core::culvert::PIPE_PRESET)
                .then_some((object, if mouth { CLOSED_PIPE_M } else { 0.0 }))
        })
        .collect();
    closed
        .iter()
        .map(|place| {
            let length = place.to_m - place.from_m;
            let beside = pipes.iter().any(|(pipe, outside)| {
                (pipe.x - place.at.0).hypot(pipe.y - place.at.1) <= length / 2.0 + outside
            });
            Violation {
                rule: Rule::RiverClosed,
                at: place.at,
                message: format!(
                    "The river or stream {} has no water over {length:.0} m: {}",
                    place.reach,
                    if beside {
                        "it runs through the ground in a pipe there"
                    } else {
                        "it stops and goes on behind that"
                    }
                ),
            }
        })
        .collect()
}

/// How far from the end of a closed stretch a pipe of its mouths lies at most, in metres.
const CLOSED_PIPE_M: f64 = 10.0;

/// The `bridge_end_hole` findings: every end of a bridge where the carriageway has neither the deck nor ground under it
/// ([`naves_core::bridge_ends`]), on the finished `ground`. `slabs` are those that carry a road before a deck.
fn bridge_end_findings(
    roads: &Roads,
    slabs: &[BridgeSpan],
    ground: &Heightmap,
    progress: &dyn Fn(&str),
) -> Vec<Violation> {
    let _span = tracing::debug_span!("fn.bridge_end_findings").entered();
    let Some(catalog) = roads.catalog.as_ref() else {
        return Vec::new();
    };
    let mut spans = bridge_spans(&roads.net, &roads.profiles.strips, catalog, &roads.graph);
    spans.extend_from_slice(slabs);
    let holes = naves_core::bridge_ends::end_holes(
        &roads.profiles.strips,
        &spans,
        &|p| ground.sample_game(p.0, p.1),
        naves_core::water::wet::WET_WIDTH_SHARE,
    );
    progress(&format!(
        "Holes at the ends of the bridges: {}, {:.0} m2 of road",
        holes.len(),
        holes.iter().fold(0.0, |sum, hole| sum + hole.area_m2)
    ));
    holes
        .into_iter()
        .map(|hole| Violation {
            rule: Rule::BridgeEndHole,
            at: hole.at,
            message: format!(
                "The road at the end of the bridge {} has neither the deck nor ground under {:.1} m2 of it, {:.2} m deep at \
                 the worst place",
                hole.bridge, hole.area_m2, hole.depth_m
            ),
        })
        .collect()
}

/// The worst place of a stretch's side: how far off, and where.
type WorstPlace = (f64, (f64, f64));

/// The findings of the soft bands of the roads beside water that the solve missed, one per road stretch at its
/// worst place: `corridor_exception` where the road stands more than [`naves_core::corridor::WATER_HANG_TOLD_M`] over what
/// the slope to the bank takes. One that stands lower than its band is none: whether it lies under water is measured on
/// what is laid ([`wet_findings`]).
fn water_beside_findings(excesses: &[naves_core::corridor::BankExcess]) -> Vec<Violation> {
    let mut worst: BTreeMap<&str, WorstPlace> = BTreeMap::new();
    for excess in excesses.iter().filter(|excess| {
        excess.water && excess.soft && excess.over_m > naves_core::corridor::WATER_HANG_TOLD_M
    }) {
        let kept = worst
            .entry(excess.a.as_str())
            .or_insert((excess.over_m, excess.at));
        if excess.over_m > kept.0 {
            *kept = (excess.over_m, excess.at);
        }
    }
    worst
        .into_iter()
        .map(|(id, (off, at))| Violation {
            rule: Rule::CorridorException,
            at,
            message: format!(
                "the road {id} stands {off:.2} m above what the slope to the bank of the water beside it takes at \
                 ({:.0}, {:.0}): it was not brought down further, to keep the road drivable",
                at.0, at.1
            ),
        })
        .collect()
}

/// The findings of the railways that run beside water (plan Task 19): a track's heights are constants and no tie moves it, so
/// where one stands under the bank top beside it (`rail_in_water`) or far above what the slope to the bank takes
/// (`corridor_exception`) it is told, once per stretch and side at its worst place.
fn rail_beside_water_findings(
    track: &RailTrack,
    plan: &WaterPlan,
    catalog: &PieceCatalog,
    tracks: &dyn Fn(&naves_core::roadnet::Stretch) -> u8,
) -> Vec<Violation> {
    let graph = RoadGraph::default();
    let mut lines =
        crate::corridor_stage::members(&graph, &track.rails, &[], catalog, tracks, false);
    let grounded: BTreeSet<&str> = track
        .rails
        .stretches
        .iter()
        .filter(|stretch| !stretch.bridge && !stretch.tunnel)
        .map(|stretch| stretch.id.as_str())
        .collect();
    lines.retain(|member| {
        member.kind == naves_core::corridor::Kind::Rail && grounded.contains(member.id.as_str())
    });
    lines.extend(plan.network.reaches.iter().map(water_member));
    let bands = naves_core::corridor::water_bands(
        &lines,
        naves_core::corridor::Kind::Rail,
        &open_bank_top(plan),
    );
    rail_band_findings(&lines, &bands, &|at| strip_height_at(&track.strips, at))
}

/// The findings of the tracks of `lines` against their `bands` beside water, `height_at` being a track's height at a place:
/// see [`rail_beside_water_findings`].
fn rail_band_findings(
    lines: &[naves_core::corridor::Member],
    bands: &[naves_core::corridor::WaterBand],
    height_at: &dyn Fn((f64, f64)) -> Option<f64>,
) -> Vec<Violation> {
    // the worst place of each stretch and side: how far it is over (under, negative), where, and the track's height
    let mut worst: BTreeMap<(String, bool), WorstPlace> = BTreeMap::new();
    for band in bands {
        let Some(height) = height_at(band.at) else {
            continue;
        };
        let (over, under) = if height < band.floor - naves_core::corridor::WATER_UNDER_TOLD_M {
            (height - band.floor, true)
        } else if height > band.ceiling + naves_core::corridor::RAIL_HANG_TOLD_M {
            (height - band.ceiling, false)
        } else {
            continue;
        };
        let Some(member) = lines.get(band.member) else {
            continue;
        };
        let kept = worst
            .entry((member.id.clone(), under))
            .or_insert((over, band.at));
        if over.abs() > kept.0.abs() {
            *kept = (over, band.at);
        }
    }
    worst
        .into_iter()
        .map(|((id, under), (over, at))| Violation {
            rule: if under {
                Rule::RailInWater
            } else {
                Rule::CorridorException
            },
            at,
            message: if under {
                format!(
                    "the railway {id} lies {:.2} m below the bank top of the water beside it at ({:.0}, {:.0}): a track's \
                     height is not changed for water",
                    -over, at.0, at.1
                )
            } else {
                format!(
                    "the railway {id} stands {over:.2} m above what the slope to the bank of the water beside it takes at \
                     ({:.0}, {:.0}): a track's height is not changed for water",
                    at.0, at.1
                )
            },
        })
        .collect()
}

/// The height of the strip of `strips` nearest to `at`, at that place, or `None` where none lies within 6 m.
fn strip_height_at(strips: &[RoadStrip], at: (f64, f64)) -> Option<f64> {
    let mut best: Option<(f64, f64)> = None;
    for strip in strips {
        for pair in strip.joints.windows(2) {
            let [a, b] = pair else { continue };
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let len2 = dx * dx + dy * dy;
            let t = if len2 > 0.0 {
                (((at.0 - a.0) * dx + (at.1 - a.1) * dy) / len2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let gap = (at.0 - a.0 - t * dx).hypot(at.1 - a.1 - t * dy);
            if gap <= 6.0 && best.is_none_or(|(least, _)| gap < least) {
                best = Some((gap, a.2 + t * (b.2 - a.2)));
            }
        }
    }
    best.map(|(_, height)| height)
}

/// The bank top of the reaches of `plan` for what runs beside them: none in a run that lies in a pipe, where no water is
/// beside the road or the track.
fn open_bank_top(plan: &WaterPlan) -> impl Fn(&str, f64) -> Option<f64> {
    let reaches: BTreeMap<&str, &naves_core::water::network::Reach> = plan
        .network
        .reaches
        .iter()
        .map(|reach| (reach.id.as_str(), reach))
        .collect();
    move |id, along| {
        if reaches.get(id).is_some_and(|reach| reach.in_culvert(along)) {
            return None;
        }
        plan.levels.bank_top(id, along)
    }
}

/// A reach of the water network as a member of the corridor.
fn water_member(reach: &naves_core::water::network::Reach) -> naves_core::corridor::Member {
    naves_core::corridor::Member::water(
        &reach.id,
        reach.points.clone(),
        reach.nodes,
        reach.channel,
        reach.class,
    )
}

/// The points of `points` every `step_m` metres along the line, and its last point.
fn points_along(points: &[(f64, f64)], step_m: f64) -> Vec<(f64, f64)> {
    let mut out: Vec<(f64, f64)> = Vec::new();
    if points.len() < 2 || !(step_m.is_finite() && step_m > 0.0) {
        out.extend(points.iter().copied().take(1));
        return out;
    }
    let mut walked = 0.0_f64;
    if let Some(&first) = points.first() {
        out.push(first);
    }
    for pair in points.windows(2) {
        let &[a, b] = pair else {
            continue;
        };
        let span = (b.0 - a.0).hypot(b.1 - a.1);
        if !span.is_finite() || span <= 0.0 {
            continue;
        }
        let mut at = step_m - walked;
        while at < span {
            out.push((a.0 + (b.0 - a.0) * at / span, a.1 + (b.1 - a.1) * at / span));
            at += step_m;
        }
        walked = (walked + span) % step_m;
    }
    if let Some(&last) = points.last() {
        out.push(last);
    }
    out
}

/// [`place_once_with`] with the railways: with `rails` their track pieces come into the network the height solve works
/// on after the roads' pieces, and the graph it is given is the final graph with the rails
/// ([`FittedGraph::with_rails`]), so that roads and rails are one solve (the rails keep their own limits, see
/// [`naves_core::profile::solve_clearing`]); the strips of the rails come back apart from [`Placed::profiles`], with
/// their `slots` indexing the pieces of `rails.chains`, chain after chain. Without rails, or with no track to solve,
/// the solve is the one of [`place_once_with`], with the same input.
///
/// # Errors
/// As [`place_once`].
#[expect(
    clippy::too_many_arguments,
    reason = "one input per source of the placement, and the rails"
)]
pub fn place_once_rails(
    graph: &RoadGraph,
    catalog: &PieceCatalog,
    base: &Heightmap,
    lots: &[LotSurface],
    entries: &[CutAccess],
    lines: &[BridgeLine],
    levelled: &[Levelled],
    rails: Option<RailInput<'_>>,
) -> Result<(Placed, Vec<RoadStrip>), BuildError> {
    let catalog = catalog.with_fresh_fits();
    place_once_rails_shared(
        graph,
        &catalog,
        base,
        lots,
        entries,
        lines,
        levelled,
        rails,
        &[],
        None,
        &BTreeSet::new(),
        None,
    )
}

#[expect(
    clippy::too_many_arguments,
    reason = "one input per source of the placement, and the rails"
)]
fn place_once_rails_shared(
    graph: &RoadGraph,
    catalog: &PieceCatalog,
    base: &Heightmap,
    lots: &[LotSurface],
    entries: &[CutAccess],
    lines: &[BridgeLine],
    levelled: &[Levelled],
    rails: Option<RailInput<'_>>,
    banks: &[naves_core::corridor::BankTie],
    water: Option<&naves_core::water::beds::Water<'_>>,
    added: &BTreeSet<String>,
    laid: Option<PlacedNetwork>,
) -> Result<(Placed, Vec<RoadStrip>), BuildError> {
    let net = match laid {
        Some(net) => net,
        None => place_network_over(graph, catalog, added)?,
    };
    let mut junctions = find_junctions(&net, graph, base);
    junctions.bridge_lines = lines.to_vec();
    hold_levelled_crossings(&mut junctions, &net, levelled, base);
    add_lot_entries(&mut junctions, &net, lots, entries, base);
    let side = side_slopes(&net, base);
    // the heights of all roads and junctions are one problem; a bridge over a road keeps its clearance in it
    // what the catalog could not measure it says in its own warnings
    let thickness = |c: &naves_core::roadnet::BridgeOverRoad| crossing_thickness(catalog, c);
    let Some(rails) = rails.filter(|r| r.chains.iter().any(|chain| !chain.is_empty())) else {
        // the water's ties reach this solve as well, or a road is dug into a bed with nothing holding it out (water plan
        // Task 5, review finding N0). The corridor's own ties between two roads are left to the track's solve: they are
        // work of the corridor step, and passing them here would change a build the water stage has not touched
        let water_ties: Vec<naves_core::corridor::BankTie> =
            banks.iter().filter(|tie| tie.water).cloned().collect();
        let decks = water.map_or_else(Vec::new, |water| {
            decks_the_water_gives_way_for(
                graph,
                &naves_core::roadnet::Rails::default(),
                water,
                catalog,
            )
        });
        let (profiles, junctions) = solve_clearing_water(
            &net,
            base,
            &junctions,
            &side,
            graph,
            &thickness,
            &[],
            &water_ties,
            &decks,
        )?;
        return Ok((
            Placed {
                net,
                junctions,
                side,
                profiles,
            },
            Vec::new(),
        ));
    };
    // the rails' track after the roads' pieces, in the network and the graph of the one solve
    let roads = net.roads.len();
    let joint = joint_network(&net, rails.chains, rails.max_grade);
    let joined = join_rails(graph, rails.rails);
    // a road and a rail that cross level are held at one height
    let mut ties = level_ties(
        &joined,
        &classify_crossings_of(&joined, rails.uncut, base, rails.nodes, &junctions.points),
    );
    ties.extend_from_slice(rails.branch_ties);
    let decks = water.map_or_else(Vec::new, |water| {
        decks_the_water_gives_way_for(graph, rails.rails, water, catalog)
    });
    let (profiles, junctions) = solve_clearing_water(
        &joint, base, &junctions, &side, &joined, &thickness, &ties, banks, &decks,
    )?;
    let (profiles, rail_strips) = split_rail_strips(profiles, roads);
    Ok((
        Placed {
            net,
            junctions,
            side,
            profiles,
        },
        rail_strips,
    ))
}

/// The network of the roads `net` with the rail pieces of `chains` after them, one chain each, and the steepest rail
/// grade: what the height solves work on when the rails are solved with the roads.
fn joint_network(net: &PlacedNetwork, chains: &[Vec<PlacedRoad>], max_grade: f64) -> PlacedNetwork {
    let mut joint = net.clone();
    joint.rail_max_grade = Some(max_grade);
    for chain in chains.iter().filter(|chain| !chain.is_empty()) {
        let first = joint.roads.len();
        joint.chains.push((first..first + chain.len()).collect());
        // a piece with no model is a profile piece of a trackbed (see `trackbed_chain`): a path, not track
        joint.path_roads.extend(
            chain
                .iter()
                .enumerate()
                .filter(|(_, piece)| piece.model.is_empty())
                .map(|(k, _)| first + k),
        );
        joint.roads.extend(chain.iter().cloned());
    }
    joint
}

/// The road graph of a project before the placement.
pub struct FittedGraph {
    /// The graph of the features without the parts of roads that OpenStreetMap draws twice (see
    /// [`drop_duplicates`]), cleaned (see [`netclean::clean`]) and smoothed when the stage is on (see
    /// [`smooth_graph_in_water`] and [`SMOOTH_ENABLED`]): its bridges are those of OpenStreetMap.
    pub built: RoadGraph,
    /// The same with every OpenStreetMap bridge built from the part that fits it, grown along the straight road
    /// as far as the part needs (see [`naves_core::bridgekind::fit_bridges_with_rails`]).
    pub graph: RoadGraph,
    /// The stretches of the railways (joined between switches and ends, cut at the map's edge, nothing else done to
    /// them). Empty with the rail stage off. Kept apart from [`FittedGraph::graph`] until the placement is rail-aware
    /// (rails: Tasks 5 to 10); [`FittedGraph::with_rails`] puts them into one graph.
    pub rails: naves_core::roadnet::Rails,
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
    /// The reaches the corridor step moved, by their ids, with their lines in map metres: what
    /// [`FlowNetwork::with_lines`](FlowNetwork::with_lines) takes. Empty without the water stage.
    pub water_lines: Vec<(String, Vec<(f64, f64)>)>,
    /// The nodes of the water the step moved, with their places.
    pub water_nodes: Vec<(i64, (f64, f64))>,
    /// The water lines under bridges and dips that the build was given, where the corridor step built them (see
    /// [`naves_core::water::network::lines_as_built`]): what every reader of them after the step reads. Lines the step
    /// did not move are as drawn.
    pub water_as_built: Vec<WaterLine>,
    /// What the corridor step made of the graph: where the members were short of each other, what moved and what it
    /// dropped; `None` when the stage is off or no two members are neighbours, so that a build in which nothing runs side
    /// by side has the `report.json` it had before (see [`crate::corridor_stage::CorridorReport`]).
    pub corridor: Option<crate::corridor_stage::CorridorReport>,
    /// The fit of the railway the corridor step took (plan Task 12): the lines of [`FittedGraph::rails`] are the ones it chose,
    /// so the placement of the track takes it instead of fitting again. `None` when the step is off — and then the placement
    /// fits the track itself.
    pub rail_fit: Option<crate::corridor_stage::RailFit>,
}

impl FittedGraph {
    /// The final graph with the rails among its stretches (in the order of their ids), their switches, and the
    /// crossings of roads and rails (see [`join_rails`]). Its stretch indices are in a different index space from
    /// [`FittedGraph::graph`] and everything built on it (`built`, the placement of `graph`): a stage that places or
    /// solves rails and roads together works on this graph and its indices only.
    #[must_use]
    pub fn with_rails(&self) -> RoadGraph {
        join_rails(&self.graph, &self.rails)
    }
}

/// What the 7 m roads inside villages and towns are laid with ([`Stages::small_streets`]). The build takes
/// [`StreetPieces::Brown`], as the game's own Chernarus and Livonia do (maintainer, 2026-12-26; he decides later whether
/// it stays so). The grey ones are for tests and measurements (the `building-check` example) and no setting of a project.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StreetPieces {
    /// The brown pieces of the 7 m road (`asf3_*`) with their junction pieces, as everywhere else: no road changes its
    /// colour, and nothing of the Sakhal archive is needed.
    #[default]
    Brown,
    /// Variant A: the grey ones (`asf3sakhal_*`), overlaid wherever the junction piece would have a brown arm.
    Grey,
    /// Variant B: the grey ones, but a bigger road keeps its junction piece, whose side arm is brown
    /// ([`PieceCatalog::with_brown_side_arms`]).
    GreyBrownSideArms,
}

impl StreetPieces {
    /// Whether the roads inside villages and towns are grey.
    fn has_grey(self) -> bool {
        self != StreetPieces::Brown
    }
}

/// Which of the stages that change the roads run: road planning (`reroute_graph`), the smoothing of the road lines
/// (`smooth_graph_in_water`), the lot stage and the railways. Each is on or off as its switch says, but they can be chosen per
/// call, so `road-analysis` runs the combinations with the same binary. The switches are constants, not project
/// settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "one switch per stage, as the constants are; an enum per switch would only hide them"
)]
pub struct Stages {
    /// Railways: the lines of rails and the trackbeds of abandoned lines (`RAIL_ENABLED`). With it off no rail-derived
    /// feature reaches the build.
    pub rail: bool,
    /// Road planning: re-route the tight curves (`REROUTE_ENABLED`).
    pub reroute: bool,
    /// The smoothing of the road lines (`SMOOTH_ENABLED`).
    pub smooth: bool,
    /// The corridor step: roads give way to the railway beside them (`CORRIDOR_ENABLED`). Without the water stage it runs
    /// only where a railway has a track: a map with none, or with abandoned trackbeds only, is built as without it.
    pub corridor: bool,
    /// The water stage: the rivers, streams, creeks and lakes of the map (`WATER_ENABLED`). With it off no water-derived
    /// feature reaches the build and no water warning is its concern.
    pub water: bool,
    /// The lot stage: car parks, camp sites and similar areas (`LOTS_ENABLED`).
    pub lots: bool,
    /// Maximum worker threads for the build (`None`: `NAVES_THREADS`, else half the available cores, at least 1).
    pub threads: Option<usize>,
    /// How many times the corridor step solves a group again with the members of a changed crossing held before it gives the
    /// group back (`None`: [`crate::corridor_stage::CROSSING_ROUNDS`]).
    pub crossing_rounds: Option<usize>,
    /// Keep the fits of this build for the next one (`naves build --no-cache`, `NAVES_CACHE=off`): the memo of the
    /// build stays either way, only the folder is not used.
    pub cache: bool,
    /// The vegetation stage: forests, hedges and trees (`VEGETATION_ENABLED`).
    pub vegetation: bool,
    /// The power line stage: poles and wires (`POWER_ENABLED`).
    pub power: bool,
    /// The building stage: the buildings of OpenStreetMap, with the models of the game's catalogue (`BUILDINGS_ENABLED`).
    /// It also needs `enabled` of the project's `[buildings]`, the OpenStreetMap data of the map and at least one
    /// building on it or one edit of a building; else no catalogue is read and the build is the one without it.
    pub buildings: bool,
    /// The small streets: `residential`, `living_street` and `service` roads are built 7 m wide
    /// ([`naves_core::features::small_streets`], `SMALL_STREETS_ENABLED`), and with grey `street_pieces` every 7 m road
    /// inside a village or town is grey ([`grey_roads`]). The build does both where it reads the features, so the
    /// planning functions that take features ([`plan_roads`], [`fitted_graph`]) do not look at it.
    pub small_streets: bool,
    /// The pieces of the 7 m roads inside villages and towns; read only where the small streets are on.
    pub street_pieces: StreetPieces,
    /// The forest object stage: hunting stands, feeding places, wood piles, beetle traps and anthills
    /// (`FOREST_OBJECTS_ENABLED`). It needs the forest outline: without `vegetation` it has no effect.
    pub forest_objects: bool,
    /// The rock stage: big rocks before the trees and stones between them (`ROCKS_ENABLED`). It needs the forest
    /// outline: without `vegetation` it has no effect.
    pub rocks: bool,
    /// The crosses stage: the summits' crosses, the wayside crosses and the shrines of OpenStreetMap
    /// (`CROSSES_ENABLED`). It needs the OpenStreetMap data of the map and the models of the install.
    pub crosses: bool,
    /// Hands out what the build placed and what is kept free ([`Generated::surroundings`]): for tools that measure.
    /// It changes nothing of the build.
    pub keep_surroundings: bool,
}

impl Stages {
    /// The stages as their switches say: road planning, the smoothing, the power lines and the small streets are off
    /// until they were judged; the water, the lots, the vegetation, the forest objects and the rocks are on
    /// (`REROUTE_ENABLED`, `SMOOTH_ENABLED`, `POWER_ENABLED`, `SMALL_STREETS_ENABLED`; `WATER_ENABLED`, `LOTS_ENABLED`,
    /// `VEGETATION_ENABLED`, `FOREST_OBJECTS_ENABLED`, `ROCKS_ENABLED`).
    pub const DEFAULT: Stages = Stages {
        rail: RAIL_ENABLED,
        reroute: REROUTE_ENABLED,
        smooth: SMOOTH_ENABLED,
        corridor: naves_core::corridor::CORRIDOR_ENABLED,
        water: naves_core::water::WATER_ENABLED,
        lots: LOTS_ENABLED,
        threads: None,
        crossing_rounds: None,
        cache: true,
        vegetation: VEGETATION_ENABLED,
        power: POWER_ENABLED,
        buildings: BUILDINGS_ENABLED,
        small_streets: SMALL_STREETS_ENABLED,
        street_pieces: StreetPieces::Brown,
        forest_objects: FOREST_OBJECTS_ENABLED,
        rocks: ROCKS_ENABLED,
        crosses: CROSSES_ENABLED,
        keep_surroundings: false,
    };

    /// [`Stages::DEFAULT`] without the vegetation, the forest objects and the rocks, as on a map that needs no plant
    /// archives of the game, and without the water: for tests and measurements of the other stages. A test of the water
    /// says `water: true`.
    pub const NO_PLANTS: Stages = Stages {
        water: false,
        vegetation: false,
        forest_objects: false,
        rocks: false,
        ..Stages::DEFAULT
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
    fitted_graph_with_rail(
        features,
        catalog,
        base,
        stages,
        in_water,
        streams,
        lots,
        bridge_water,
        None,
    )
}

/// [`fitted_graph_from`] with what the railways need to be fitted and measured in the corridor step (the project's `[rail]`
/// options): the platforms of its stations and the ways that are industrial. Without them the same graph is built, with a
/// corridor step that knows no platform.
#[must_use]
#[expect(clippy::too_many_arguments, reason = "one input per source and switch")]
pub fn fitted_graph_with_rail(
    features: &[Feature],
    catalog: &PieceCatalog,
    base: &Heightmap,
    stages: Stages,
    in_water: WaterTest<'_>,
    streams: &[Vec<(f64, f64)>],
    lots: &[LotArea],
    bridge_water: &[WaterLine],
    rail: Option<RailOptions<'_>>,
) -> FittedGraph {
    fitted_graph_switched(
        features,
        &RoadChanges::default(),
        catalog,
        base,
        stages,
        in_water,
        streams,
        lots,
        bridge_water,
        netclean::Switches::DEFAULT,
        rail,
        None,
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
///
/// `changes` is what the buildings change on the roads, by the stretches of the graph of `features` ([`apply`]).
#[must_use]
#[expect(clippy::too_many_arguments, reason = "one input per source and switch")]
pub fn fitted_graph_switched(
    features: &[Feature],
    changes: &RoadChanges,
    catalog: &PieceCatalog,
    base: &Heightmap,
    stages: Stages,
    in_water: WaterTest<'_>,
    streams: &[Vec<(f64, f64)>],
    lots: &[LotArea],
    bridge_water: &[WaterLine],
    switches: netclean::Switches,
    rail: Option<RailOptions<'_>>,
    network: Option<&FlowNetwork>,
) -> FittedGraph {
    fitted_graph_until(
        features,
        changes,
        catalog,
        base,
        stages,
        in_water,
        streams,
        lots,
        bridge_water,
        switches,
        rail,
        network,
        &Stop::NEVER,
    )
}

/// [`fitted_graph_switched`] until `stop` is asked: the graph is not the build's then, and the caller throws it away.
#[expect(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "one input per source and switch; the stages of the clean-up run in a row"
)]
fn fitted_graph_until(
    features: &[Feature],
    changes: &RoadChanges,
    catalog: &PieceCatalog,
    base: &Heightmap,
    stages: Stages,
    in_water: WaterTest<'_>,
    streams: &[Vec<(f64, f64)>],
    lots: &[LotArea],
    bridge_water: &[WaterLine],
    switches: netclean::Switches,
    rail: Option<RailOptions<'_>>,
    network: Option<&FlowNetwork>,
    stop: &Stop,
) -> FittedGraph {
    // The railways are put aside while the road stages run (they get the join step when the graph is built and the cut at
    // the map's edge when the features are made, nothing else), and come back with the final graph. rails: Task 5.
    let (road_graph, rails) = split_rails(&build_graph(features));
    // what the buildings change on the roads, before anything reads the graph
    let road_graph = apply(&road_graph, changes);
    // a roundabout smaller than `ROUNDABOUT_KEEP_M` or than the tightest arc of its surface is a plain crossing
    let (roundabouts_collapsed, roundabouts) =
        collapse_small_rings(&road_graph, &|f| catalog.tightest_arc(f));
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
        upper: &[],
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
        let _span = tracing::debug_span!("stage.lots_assess").entered();
        naves_core::lot::assess(lots, base, in_water)
    } else {
        (Vec::new(), Vec::new())
    };
    let groups = if stages.lots {
        let _span = tracing::debug_span!("stage.lots_groups").entered();
        netclean::lot::groups(&assessed)
    } else {
        Vec::new()
    };
    // the clean-up runs between the lot work and is timed out of it: its lot step is its first, but it is one run
    // with the other four steps and cannot be separated from them
    let started_clean = std::time::Instant::now();
    let (built, mut clean) = {
        let _span = tracing::debug_span!("stage.clean").entered();
        let (built, clean) = netclean::clean_with_switches(
            &deduplicated,
            &|f| f.width_m(),
            cell_m,
            &groups,
            switches,
        );
        squared_if(switches.square, built, clean, catalog)
    };
    let clean_time = started_clean.elapsed();
    clean.roundabouts = roundabouts;
    let decided = if stages.lots {
        let _span = tracing::debug_span!("stage.lots_surfaces").entered();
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
    // the lots the corridor step holds roads in: the ones the lot stage took, and none at all when it is off — the clean-up's
    // groups are a part of them, and the step needs the outlines, not the groups
    let held_lots: Vec<crate::corridor_stage::HeldLot<'_>> =
        lot_report.as_ref().map_or_else(Vec::new, |report| {
            report
                .assessed
                .iter()
                .map(|assessed| crate::corridor_stage::HeldLot::new(&assessed.area))
                .collect()
        });
    // a family without a curve piece has nothing that counts as tight
    let radius =
        |s: &naves_core::roadnet::Stretch| min_radius(catalog, s.family).unwrap_or(f64::INFINITY);
    // both stages below are off in the build, and they do not know yet that a road can change its colour: before one is
    // switched on, it must get such a road in one piece, as the corridor step does (`one_piece`, `in_colours`), or it
    // plans and smooths each part on its own, with fixed ends where only the colour changes
    let (built, reroute, reroute_time) = if stages.reroute {
        let _span = tracing::debug_span!("stage.reroute").entered();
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
        let _span = tracing::debug_span!("stage.smooth").entered();
        let started = std::time::Instant::now();
        let (smoothed, report) =
            smooth_graph_in_water(&built, &radius, in_water, &SmoothParams::default());
        (smoothed, Some(report), started.elapsed())
    } else {
        (built, None, std::time::Duration::ZERO)
    };
    // the corridor step: the track is fitted plainly, then the roads beside it give way and, where that is not enough, the
    // railway moves as a whole (spec 5.1 to 5.3, `CORRIDOR_ENABLED`). With the water stage it runs for roads and water
    // beside them too, with or without railways; without it, only where a railway has a track
    let areas_of_water = network.map(FlowNetwork::obstacles);
    let (built, rails, corridor, rail_fit, moved_water) = if stages.rail || network.is_some() {
        // how many tracks each stretch of the railway carries: the most of its ways (see `place_rails`)
        let tracks = tracks_per_stretch(features);
        // the map's extent as the terrain covers it: an end that lies that close to a side leaves the map there
        let extent = f64::from(base.size.saturating_sub(1)) * f64::from(base.cell_m);
        let holds = crate::corridor_stage::Holds {
            lots: &held_lots,
            map_m: ((0.0, 0.0), (extent, extent)),
            network,
            areas: areas_of_water
                .as_deref()
                .unwrap_or_else(|| rail.map_or(&[][..], |o| o.areas)),
        };
        // the platforms the track's sides widen for, as the placement lays them beside the track (R43): the corridor step
        // measures the room the platform of a station needs beside the loop track beside it
        let no_industrial: BTreeSet<i64> = BTreeSet::new();
        let (rail_nodes, rail_platforms, industrial) = rail.map_or_else(
            || (&[][..], &[][..], &no_industrial),
            |o| (o.nodes, o.platforms, o.industrial),
        );
        // the spacing of the track is the rail stage's, not the corridor's (spec 4.1): what a platform beside it lacks, the
        // track is pulled aside for here, before it is fitted (R54, plan Task 12)
        let rails = platform_pull_rails(
            &built,
            &rails,
            (rail_nodes, rail_platforms, features),
            base,
            &tracks,
        );
        if stages.corridor && (network.is_some() || has_track(&rails, features)) {
            let _span = tracing::debug_span!("stage.corridor").entered();
            // a road that changes its colour is one line here
            let (whole, colours) = one_piece(&built);
            let platforms = platform_lines(&whole, &rails, (rail_nodes, rail_platforms, features));
            let strict = strict_nodes(&rails, rail_nodes);
            let spec = crate::corridor_stage::RailSpec {
                small_ok: &|stretch| spur_or_industrial(stretch, features, industrial),
                skip_widen: &|stretch| trackbed(stretch, features),
                skip: &|stretch| stretch.tunnel || trackbed(stretch, features),
                strict_nodes: &strict,
                platforms: &platforms,
                crossing_rounds: stages
                    .crossing_rounds
                    .unwrap_or(crate::corridor_stage::CROSSING_ROUNDS),
                stop: stop.clone(),
            };
            let (moved, moved_rails, report, carry) = crate::corridor_stage::run(
                &whole,
                &rails,
                bridge_water,
                catalog,
                base,
                &holds,
                &tracks,
                &spec,
            );
            (
                in_colours(&moved, &colours),
                moved_rails,
                report.touched().then_some(report),
                carry.rail_fit,
                (carry.water_lines, carry.water_nodes),
            )
        } else {
            (built, rails, None, None, (Vec::new(), Vec::new()))
        }
    } else {
        (built, rails, None, None, (Vec::new(), Vec::new()))
    };
    let (water_lines, water_nodes) = moved_water;
    // the one place where the drawn water lines become the built ones: every reader after the step reads these
    let water_as_built = water_as_built(bridge_water, network, (&water_lines, &water_nodes));
    let upper = upper_as_built(network, (&water_lines, &water_nodes));
    let water = BridgeWater {
        lines: &water_as_built,
        in_water,
        upper: &upper,
    };
    let (graph, bridges) = {
        let _span = tracing::debug_span!("stage.bridges").entered();
        fit_bridges_with_rails(
            &built,
            &|site| choose(catalog, site),
            &ground,
            &water,
            &levelled,
            &rails,
        )
    };
    FittedGraph {
        built,
        graph,
        rails,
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
        water_lines,
        water_nodes,
        water_as_built,
        corridor,
        rail_fit,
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

/// The catalog of the build with the fits kept between builds, where the build keeps them
/// ([`crate::fitcache::store`]).
fn catalog_with_fits(catalog: PieceCatalog, fits: Option<&Arc<FitCache>>) -> PieceCatalog {
    match fits {
        Some(fits) => catalog.with_fit_store(Arc::clone(fits) as Arc<dyn FitStore>),
        None => catalog,
    }
}

/// Trims the fits kept between builds to their size limit, if the build keeps them.
fn trim_fits(fits: Option<&Arc<FitCache>>) {
    if let Some(fits) = fits {
        fits.trim();
    }
}

/// How many tracks each stretch of the railway carries: the most of its ways (see `place_rails`).
fn tracks_per_stretch(features: &[Feature]) -> impl Fn(&naves_core::roadnet::Stretch) -> u8 + '_ {
    let mut way_tracks: BTreeMap<i64, u8> = BTreeMap::new();
    for feature in features {
        if let FeatureKind::Rail { tracks, .. } = &feature.kind {
            let slots = way_tracks.entry(feature.way_id).or_insert(1);
            *slots = (*slots).max(*tracks);
        }
    }
    move |stretch: &naves_core::roadnet::Stretch| {
        stretch_ways(&stretch.id)
            .iter()
            .filter_map(|way| way_tracks.get(way).copied())
            .max()
            .unwrap_or(1)
    }
}

/// The length of the bridge model a bridge over a dip on a road of `family` gets.
fn model_length(catalog: &PieceCatalog, family: naves_core::catalog::Family) -> Option<f64> {
    longest_bridge(catalog, family).map(|model| model.length)
}

/// The metres of the reaches of one class in kilometres.
#[derive(Debug, Clone, Copy, Default, PartialEq, serde::Serialize)]
pub struct LineKm {
    /// With water pieces.
    pub water_km: f64,
    /// Dug, with no water piece.
    pub streambed_km: f64,
    /// Left out under a road or a railway, or drawn in a culvert.
    pub culvert_km: f64,
    /// Of the rest, where no water can be seen over the whole width of the channel; not measured for creeks.
    pub hidden_km: f64,
}

/// The crossings of the roads and of the railways with the water.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
pub struct CrossingsReport {
    /// Of roads and paths.
    pub road: CrossingCounts,
    /// Of railways.
    pub rail: CrossingCounts,
}

/// What the water stage came to, `water` of `build/report.json`; only a build with the stage on and water on its map
/// has it.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct WaterReport {
    /// The rivers and canals.
    pub rivers: LineKm,
    /// The streams.
    pub streams: LineKm,
    /// The creeks, ditches and drains.
    pub creeks: LineKm,
    /// The lakes, ponds and reservoirs.
    pub lakes: usize,
    /// How many of them have a water plane.
    pub lakes_with_plane: usize,
    /// The ground the beds moved, in cubic metres, by the kind of water.
    pub moved_m3: BTreeMap<BedKind, Moved>,
    /// How many terrain vertices are cut deeper than [`naves_core::water::beds::DEEP_CUT_M`].
    pub deep_cut_vertices: usize,
    /// How many reaches and lakes have such a vertex.
    pub deep_cut_waters: usize,
    /// The deepest place of each of the ten waters that cut deepest.
    pub deepest_cuts: Vec<DeepCut>,
    /// The crossings by kind.
    pub crossings: CrossingsReport,
    /// How many stretches of reaches the culverts and the `tunnel=culvert` runs leave out, and the fords raise.
    pub spans: usize,
    /// The waterways moved off a spur they were drawn across.
    pub spur_moves: SpurMoves,
    /// The ten longest stretches of the rivers and streams that show no water ([`LineKm::hidden_km`]).
    pub hidden: Vec<HiddenRun>,
}

/// How many stretches [`WaterReport::hidden`] holds.
const HIDDEN_LISTED: usize = 10;

/// What of the carve the report needs: the plan outlives the carved terrain.
#[derive(Debug, Clone)]
struct BedFigures {
    moved: BTreeMap<BedKind, Moved>,
    deep_cuts: usize,
    deep_cut_waters: usize,
    deepest: Vec<DeepCut>,
}

impl WaterReport {
    /// The measures of the plan and of the pieces that were laid, over the finished `ground`.
    fn of(
        plan: &WaterPlan,
        surfaces: &naves_core::water::pieces::Surfaces,
        ground: &Heightmap,
    ) -> WaterReport {
        let pieces = &surfaces.counts;
        let mut hidden = naves_core::water::wet::hidden_runs(
            &plan.network,
            &plan.spans,
            &naves_core::water::wet::Sheets::of(&surfaces.sheets),
            f64::from(ground.size.saturating_sub(1)) * f64::from(ground.cell_m),
            &|p| ground.sample_game(p.0, p.1),
        );
        let hidden_m = |river: bool| -> f64 {
            hidden
                .iter()
                .filter(|run| run.river == river)
                .map(|run| run.length_m)
                .fold(0.0, |sum, m| sum + m)
        };
        let (rivers_m, streams_m) = (hidden_m(true), hidden_m(false));
        hidden.sort_by(|a, b| b.length_m.total_cmp(&a.length_m));
        hidden.truncate(HIDDEN_LISTED);
        let km = |class| {
            let lengths = pieces.lengths.get(&class).copied().unwrap_or_default();
            LineKm {
                water_km: lengths.water_m / 1000.0,
                streambed_km: lengths.bed_m / 1000.0,
                culvert_km: lengths.culvert_m / 1000.0,
                hidden_km: match class {
                    WaterClass::River => rivers_m / 1000.0,
                    WaterClass::Stream => streams_m / 1000.0,
                    WaterClass::Creek => 0.0,
                },
            }
        };
        let beds = plan.beds.as_ref();
        WaterReport {
            hidden,
            spur_moves: plan.spurs.clone(),
            rivers: km(WaterClass::River),
            streams: km(WaterClass::Stream),
            creeks: km(WaterClass::Creek),
            lakes: plan.network.lakes.iter().filter(|l| l.has_level()).count(),
            lakes_with_plane: pieces.lakes_with_plane,
            moved_m3: beds.map(|b| b.moved.clone()).unwrap_or_default(),
            deep_cut_vertices: beds.map_or(0, |b| b.deep_cuts),
            deep_cut_waters: beds.map_or(0, |b| b.deep_cut_waters),
            deepest_cuts: beds.map(|b| b.deepest.clone()).unwrap_or_default(),
            crossings: plan.crossing_counts,
            spans: plan.spans.values().map(Vec::len).sum(),
        }
    }

    /// The measures as lines of the build's log.
    #[must_use]
    pub fn log_lines(&self) -> Vec<String> {
        let km = |name: &str, l: LineKm| {
            format!(
                "{name} {:.2} km water, {:.2} km streambed, {:.2} km culvert",
                l.water_km, l.streambed_km, l.culvert_km
            )
        };
        let mut lines = vec![format!(
            "Water measures: {}; {}; {}; {} of {} lakes with a plane",
            km("rivers", self.rivers),
            km("streams", self.streams),
            km("creeks", self.creeks),
            self.lakes_with_plane,
            self.lakes
        )];
        let moved: Vec<String> = self
            .moved_m3
            .iter()
            .map(|(kind, m)| format!("{kind:?} {:.0} cut {:.0} fill", m.cut_m3, m.fill_m3))
            .collect();
        lines.push(format!(
            "Water measures: m3 {}; {} vertices of {} waters cut deeper than {:.0} m",
            moved.join(", "),
            self.deep_cut_vertices,
            self.deep_cut_waters,
            naves_core::water::beds::DEEP_CUT_M
        ));
        lines.extend(self.deepest_cuts.iter().map(|cut| {
            format!(
                "Water measures: cut {:.1} m at ({:.0}, {:.0}), {:?} {}",
                cut.depth_m, cut.x, cut.y, cut.kind, cut.water
            )
        }));
        let of = |c: CrossingCounts| {
            format!(
                "{} bridge, {} bridge without a deck, {} added bridge, {} causeway, {} culvert, {} ford",
                c.bridge, c.no_bridge, c.added_bridge, c.causeway, c.culvert, c.ford
            )
        };
        lines.push(format!(
            "Water measures: crossings road {}; rail {}; {} spans",
            of(self.crossings.road),
            of(self.crossings.rail),
            self.spans
        ));
        lines.push(format!(
            "Water measures: no water to see over {:.0} m of rivers and {:.0} m of streams",
            self.rivers.hidden_km * 1000.0,
            self.streams.hidden_km * 1000.0
        ));
        lines.extend(self.hidden.iter().map(|run| {
            format!(
                "Water measures: no water to see over {:.0} m at ({:.0}, {:.0}), {} {}",
                run.length_m,
                run.x,
                run.y,
                if run.river { "River" } else { "Stream" },
                run.water
            )
        }));
        let spurs = &self.spur_moves;
        lines.push(format!(
            "Water measures: {} waterways moved off spurs over {:.0} m; {} places stay for a crossing, {} have no line \
             within reach that gains",
            spurs.reaches, spurs.metres, spurs.left_crossing, spurs.left_no_gain
        ));
        lines
    }
}

/// The water of the build's map as the water stage reads it before the corridor step (water plan Task 5, ruling 8): the
/// flow network of its waterways and areas, and what reading it found.
pub struct WaterIn {
    /// The flow network of the waterways, over the terrain the beds are dug into.
    pub network: FlowNetwork,
    /// The network as it is drawn, before [`move_off_spurs`](naves_core::water::spurs::move_off_spurs).
    pub drawn: FlowNetwork,
    /// What that move did.
    pub spurs: SpurMoves,
    /// What [`flow_network`](naves_core::water::network::flow_network) could not take: a way in a tunnel, a reach it
    /// turned.
    pub findings: Vec<Violation>,
    /// The project's `[water] lake_depth_m`: the depth of a lake's bed below its level.
    pub lake_depth_m: f64,
    /// The waterways and their points, which the crossings read the fords from.
    pub features: Vec<Feature>,
    /// The ids of the road ways tagged `ford`.
    pub ford_ways: BTreeSet<i64>,
}

/// The water of a build's map: the flow network on the lines the corridor step moved, the levels along it, and what
/// reading them found. It is what [`naves_core::water::beds::carve`] digs and what the height solves hold the roads to.
pub struct WaterPlan {
    /// The flow network, with the lines of the reaches the corridor step moved
    /// ([`with_lines`](FlowNetwork::with_lines)).
    pub network: FlowNetwork,
    /// The water surface and the bank top of every reach, and the level of every lake.
    pub levels: naves_core::water::levels::Levels,
    /// The project's `[water] lake_depth_m`.
    pub lake_depth_m: f64,
    /// The plan of the lake planes, made before the beds are dug so that the carve raises the ground inside a plane and
    /// outside the outline above the water (water plan Task 6, ruling 9).
    pub planes: naves_core::water::pieces::LakePlanes,
    /// What the network and the levels found (`waterway_uphill` and the network's own findings): the findings of the
    /// stage, which the next task brings into the report.
    pub findings: Vec<Violation>,
    /// Where roads and rails cross the water and what is made there (water plan Task 7).
    pub crossings: Vec<naves_core::water::crossings::WaterCrossing>,
    /// What the culverts and the fords take of the reaches: the beds and the water pieces read the same spans.
    pub spans: naves_core::water::crossings::Spans,
    /// The culvert crossings, whose water goes through a pipe under the road or the track
    /// ([`naves_core::water::passages`]).
    pub passages: Vec<naves_core::water::crossings::Passage>,
    /// Where the roads, tracks and lots stand as they are built: what the pipes lie under.
    pub stands: Vec<naves_core::water::stands::Stand>,
    /// The fords, which the height solves tie the road to.
    pub fords: Vec<naves_core::water::crossings::FordZone>,
    /// The waterways and their points, as in [`WaterIn::features`].
    pub features: Vec<Feature>,
    /// As in [`WaterIn::ford_ways`].
    pub ford_ways: BTreeSet<i64>,
    /// What the carve moved, for the report.
    beds: Option<BedFigures>,
    /// The crossings by kind, counted once the bridges are built.
    crossing_counts: CrossingsReport,
    /// The reaches that are built off the line they are drawn on, moved off a spur or by the corridor step, with both
    /// lines: what the surroundings of the power lines and the vegetation follow.
    pub moved: Vec<MovedReach>,
    /// The reaches the corridor step moved, from the line it was given.
    moved_by_corridor: Vec<MovedReach>,
    /// How high the reaches that made room beside a road or a track may stand.
    held: naves_core::water::stands::Caps,
    /// What the move off the spurs did, for the report.
    spurs: SpurMoves,
}

impl WaterPlan {
    /// The water the height solves read.
    fn water(&self) -> naves_core::water::beds::Water<'_> {
        naves_core::water::beds::Water::of(&self.network, &self.levels)
    }

    /// The parts of the upper courses of the rivers under their bridges.
    fn bridged(&self) -> Vec<naves_core::water::crossings::Part> {
        naves_core::water::upper::bridged(&self.network, &self.crossings, &self.spans)
    }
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
    /// What the corridor step made of the graph ([`FittedGraph::corridor`]): `None` when the stage is off or no two
    /// members are neighbours.
    pub corridor: Option<crate::corridor_stage::CorridorReport>,
    /// The stretches of the railways ([`FittedGraph::rails`]); empty with the rail stage off.
    pub rails: naves_core::roadnet::Rails,
    /// The railways' track as placed and solved with the roads of the final placement; `None` unless the caller asked
    /// for the rails (the build does with the rail stage on).
    pub rail_track: Option<RailTrack>,
    /// The bank ties of the lines as they are placed ([`naves_core::corridor::bank_ties`]): the members that run side
    /// by side, whose heights the slope between them holds together (spec 6.2). Both height solves take them.
    pub banks: Vec<naves_core::corridor::BankTie>,
    /// The water of the map, with the water stage on; `None` with it off.
    pub water: Option<WaterPlan>,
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
    let catalog = catalog.with_fresh_fits();
    plan_roads_from(
        features,
        &RoadChanges::default(),
        &catalog,
        base,
        water,
        &[],
        lakes,
        frame,
        stages,
        lots,
        None,
        // the water stage's network is the build's own reading of the OpenStreetMap copy
        // ([`plan_roads_as_built`]), not what this measurement has in hand
        None,
        switches,
        &Stop::NEVER,
        progress,
    )
}

/// What the build asks of the placement for the railways: the ways whose tags say they are industrial, the steepest grade of
/// the project (`[rail] max_grade`), the railway points and the platforms of the stations. Given, the track is placed and
/// solved with the roads, and the corridor step fits it and measures its platforms (plan Task 12).
#[derive(Clone, Copy)]
pub struct RailOptions<'a> {
    /// The rail ways tagged `usage=industrial`: their stretches may be fitted with the small set.
    pub industrial: &'a BTreeSet<i64>,
    /// The steepest grade the height solve allows a track, as the project's `[rail] max_grade` gives it.
    pub max_grade: f64,
    /// The railway points of the extract (a station, a signal, a stop).
    pub nodes: &'a [naves_core::railgraph::RailNode],
    /// The `railway=platform` ways, in map metres.
    pub platforms: &'a [Vec<(f64, f64)>],
    /// The water drawn as an area, in map metres (from the project's water polygons): the corridor step keeps the roads and railways it moves
    /// clear of them.
    pub areas: &'a [naves_core::corridor::Obstacle],
}

/// The areas of water of the project (the priority of a lake, a pond or a river drawn as an area) as the outlines the
/// corridor step keeps clear of, in map metres. An area whose outline cannot be projected is left out, as
/// [`naves_core::validate::water_test`] does; the holes of an area are not kept clear of.
fn water_areas(lakes: &[LandPolygon], frame: &MapGeo) -> Vec<naves_core::corridor::Obstacle> {
    lakes
        .iter()
        .filter(|p| p.priority == naves_core::validate::WATER_PRIORITY)
        .enumerate()
        .filter_map(|(i, p)| {
            let outline: Option<Vec<(f64, f64)>> = p
                .outer
                .iter()
                .map(|&(lat, lon)| frame.to_map(lat, lon).ok())
                .collect();
            Some(naves_core::corridor::Obstacle {
                id: format!("water-area-{i}"),
                outline: outline?,
                margin_m: naves_core::water::WATER_AREA_MARGIN_M,
            })
        })
        .collect()
}

/// [`plan_roads_with`] with the water under bridges and dips given apart from the water road planning avoids: `water` is
/// what road planning keeps a route from crossing more often than the drawn line does. `bridge_water` are the water lines
/// under the OpenStreetMap bridges ([`bridge_water_lines`]): a line that crosses a bridge is something underneath
/// it, so the bridge is split around the part that spans it (see [`fit_bridges_with_water`]), and a dip over one is
/// reported rather than filled ([`naves_core::dips::decide`]; with no `bridge_water` the dips read `water`). After the
/// corridor step every reader takes these lines as built ([`FittedGraph::water_as_built`]). `changes` is as for
/// [`fitted_graph_switched`].
#[expect(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "one input per source and switch; the steps read in the order the build takes them"
)]
fn plan_roads_from(
    features: &[Feature],
    changes: &RoadChanges,
    catalog: &PieceCatalog,
    base: &Heightmap,
    water: &[Vec<(f64, f64)>],
    bridge_water: &[WaterLine],
    lakes: &[LandPolygon],
    frame: &MapGeo,
    stages: Stages,
    lots: &[LotArea],
    rail_options: Option<RailOptions<'_>>,
    water_in: Option<WaterIn>,
    switches: netclean::Switches,
    stop: &Stop,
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
        water_lines,
        water_nodes,
        water_as_built,
        corridor,
        rail_fit,
        mut rails,
        ..
    } = {
        let _span = tracing::debug_span!("stage.fitted_graph").entered();
        let off_spurs = water_in
            .as_ref()
            .map(|input| lines_off_spurs(bridge_water, input));
        fitted_graph_until(
            features,
            changes,
            catalog,
            base,
            stages,
            &water_test(lakes, frame),
            water,
            lots,
            off_spurs.as_deref().unwrap_or(bridge_water),
            switches,
            rail_options,
            water_in.as_ref().map(|input| &input.network),
            stop,
        )
    };
    stop.check()?;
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
    // the railways' track is placed before the roads' heights are solved, and solved with them
    let map_m = frame.map_size_m();
    // the lines of the roads a widened curve of the railway must not cut across: the graph the placement works on, which
    // the corridor step has moved (spec 5.4), never the lines of OpenStreetMap
    let road_lines: Vec<Vec<(f64, f64)>> = widened
        .stretches
        .iter()
        .filter(|s| !s.tunnel)
        .map(|s| s.points.clone())
        .collect();
    let strict = rail_options.map(|o| strict_nodes(&rails, o.nodes));
    let mut rail_track = rail_options.zip(strict.as_ref()).map(|(o, strict)| {
        let _span = tracing::debug_span!("stage.place_rails").entered();
        let roads = RailRoads::from_graph(&widened, &rails, base).with_platforms(
            &widened,
            &rails,
            (o.nodes, o.platforms, features),
        );
        place_rails(
            features,
            o.industrial,
            &rails,
            strict,
            catalog,
            map_m,
            &road_lines,
            &roads,
            rail_fit.as_ref(),
        )
    });
    // the railways are the placed ones (with their curves widened) for every stage after the placement
    if let Some(track) = &rail_track {
        rails = track.rails.clone();
    }
    stop.check()?;
    // the water of the map: on the lines the corridor step made, and from there beside what is built
    let mut laid: Option<PlacedNetwork> = None;
    let mut network = None;
    if let Some(input) = &water_in {
        let pieces = place_network_over(&widened, catalog, &BTreeSet::new())?;
        network = Some(water_beside_built(
            input,
            (&water_lines, &water_nodes),
            (&widened, &pieces, &rails),
            surfaces,
            features,
            base,
            progress,
        ));
        laid = Some(pieces);
    }
    let water_as_built = match (&water_in, &network) {
        (Some(input), Some((_, network, _))) => lines_as_built(
            &lines_off_spurs(bridge_water, input),
            &moved_reaches(&input.network, network),
        ),
        _ => water_as_built,
    };
    // the dips read the lines under the bridges rather than `water`: a dip over one of them is reported, not filled. A
    // build's OpenStreetMap reader keeps streams, rivers and canals only, so no ditch or drain is in either set
    let dips_water: Vec<Vec<(f64, f64)>> = if water_as_built.is_empty() {
        water.to_vec()
    } else {
        water_as_built
            .iter()
            .map(|line| line.points.clone())
            .collect()
    };
    let river_beds = network.as_ref().map_or_else(Vec::new, |(_, network, _)| {
        river_beds(network, f64::from(base.cell_m))
    });
    let mut stayed: Vec<Violation> = Vec::new();
    let mut water = water_in
        .zip(network)
        .map(|(input, (settled, network, told))| {
            stayed = told;
            water_plan(input, (&settled, network), base, catalog, progress)
        });
    // an abandoned line (a path on the old line, no track) is interrupted where it stands in water, before anything is
    // solved: it has no bridge, and its bed would hold the ground of the river. Where it would need a large cut or fill is known only after the solve (below).
    let mut trackbed_cut_found: Vec<Violation> = Vec::new();
    if let Some(o) = rail_options {
        let trackbed = trackbed_ways(features);
        let is_trackbed = |s: &naves_core::roadnet::Stretch| {
            stretch_ways(&s.id).iter().any(|w| trackbed.contains(w))
        };
        let mut cuts: Vec<naves_core::roadnet::BridgeSpan> = Vec::new();
        let wet = water_test(lakes, frame);
        let (in_water, found) = trackbed_cuts(&rails, &is_trackbed, &[], &[], base, &|p| {
            if wet(p) {
                return Some(UnderTrackbed::Water);
            }
            river_beds
                .iter()
                .any(|(line, half)| {
                    naves_core::railclear::distance_to(p, line).is_some_and(|d| d <= *half)
                })
                .then_some(UnderTrackbed::RiverBed)
        });
        cuts.extend(in_water);
        trackbed_cut_found.extend(found);
        if !cuts.is_empty() {
            let _span = tracing::debug_span!("stage.place_rails_water").entered();
            let before: BTreeSet<String> = rails.stretches.iter().map(|s| s.id.clone()).collect();
            rails = naves_core::roadnet::rails_with_bridge_spans(&rails, &cuts);
            let cut: Vec<String> = rails
                .stretches
                .iter()
                .filter(|s| s.bridge && !before.contains(&s.id))
                .map(|s| s.id.clone())
                .collect();
            rails.interrupted.extend(cut);
            let roads = RailRoads::from_graph(&widened, &rails, base).with_platforms(
                &widened,
                &rails,
                (o.nodes, o.platforms, features),
            );
            let track = place_rails_again(
                features,
                o.industrial,
                &rails,
                &strict_nodes(&rails, o.nodes),
                catalog,
                map_m,
                &road_lines,
                &roads,
            );
            rails = track.rails.clone();
            rail_track = Some(carry_widening(rail_track.take(), track));
        }
    }
    // where the roads and the rails cross the water, on the lines as they are now (water plan Task 7)
    let cell_m = f64::from(base.cell_m);
    if let Some(plan) = water.as_mut() {
        cross_water(plan, &widened, &rails, features, cell_m);
    }
    let crossed_rails = rails.clone();
    let water_at = water.as_ref().map(WaterPlan::water);
    // the bank ties of the lines as they are placed (spec 6.2): two members side by side may differ in height by no
    // more than the slope between them takes. They are made once, from the lines and the ground the height solve is
    // given, so that a tie and the rows it joins come from the same place
    let tracks = tracks_per_stretch(features);
    let bank_ties_of = |graph: &RoadGraph, rails: &naves_core::roadnet::Rails| {
        let mut ties = banks_of(graph, rails, &water_as_built, catalog, &tracks);
        // and the water's own floor: a road that lies in the bed of a reach or a lake is held at or above its bank top
        // and where a road runs beside a reach, to the band over that water's bank top (corridor plan Task 19)
        if let Some((water, plan)) = water_at.as_ref().zip(water.as_ref()) {
            let floors = water_ties(graph, water, &plan.levels, &plan.fords);
            ties.extend(water_pair_ties(
                graph, rails, plan, catalog, &tracks, floors,
            ));
            // and over a culvert crossing it leaves room for a pipe over the lowest bed the water may have there
            let lines: Vec<(String, Vec<(f64, f64)>)> = graph
                .stretches
                .iter()
                .filter(|stretch| !stretch.tunnel && !stretch.bridge)
                .map(|stretch| (stretch.id.clone(), stretch.points.clone()))
                .collect();
            ties.extend(naves_core::water::passages::road_ties(
                &plan.network,
                &plan.levels,
                &plan.crossings,
                &lines,
            ));
        }
        ties
    };
    let banks = bank_ties_of(&widened, &rails);
    stop.check()?;
    let (first, first_rails) = {
        let _span = tracing::debug_span!("stage.place_once").entered();
        place_once_rails_shared(
            &widened,
            catalog,
            base,
            surfaces,
            &entries,
            &lines,
            &levelled,
            rail_track
                .as_ref()
                .zip(rail_options)
                .map(|(track, o)| RailInput {
                    rails: &rails,
                    chains: &track.chains,
                    max_grade: o.max_grade,
                    branch_ties: &track.branch_ties,
                    nodes: o.nodes,
                    uncut: None,
                }),
            &banks,
            water_at.as_ref(),
            &BTreeSet::new(),
            laid.take(),
        )?
    };
    stop.check()?;
    let dips = |graph: &RoadGraph, placed: &Placed, bridges: bool| {
        find_dips(
            graph,
            &placed.net,
            &placed.profiles,
            base,
            &dips_water,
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
    // the bridges the rivers without one ask for, on the lines the crossings were read on (water plan Task 7)
    let added = water.as_ref().map_or_else(Default::default, |plan| {
        naves_core::water::bridges::added_bridges(&plan.crossings, &plan.network, &rails, catalog)
    });
    // the roads' cuts from bank to bank of the rivers without a bridge, read on the lines as they are
    let rivers = water.as_ref().map_or_else(Default::default, |plan| {
        naves_core::water::bridges::road_cuts(
            &plan.crossings,
            &plan.network,
            &plan.levels,
            &widened,
            &|p| f64::from(base.sample(p.0, p.1).height),
            cell_m,
        )
    });
    let (mut decided, separations, rail_spans) = {
        let _span = tracing::debug_span!("stage.dips").entered();
        let decided = dips(&widened, &first, true);
        // a road that passes over a rail it is no bridge over becomes one there, as over a dip
        let mut separations = Vec::new();
        if let Some(o) = rail_options {
            separations.extend(separation_spans(
                &widened,
                &rails,
                base,
                o.nodes,
                catalog,
                &first.junctions.points,
            ));
        }
        // a rail that passes over a road it is no bridge over becomes one there: the rail's stretch is cut and the rails are
        // placed again, with a chain of bridge models over the road
        let mut rail_spans = Vec::new();
        if let Some(o) = rail_options {
            let trackbed = trackbed_ways(features);
            let is_trackbed = |s: &naves_core::roadnet::Stretch| {
                stretch_ways(&s.id).iter().any(|w| trackbed.contains(w))
            };
            rail_spans = rail_separation_spans(
                &widened,
                &rails,
                base,
                o.nodes,
                catalog,
                &first.junctions.points,
                &is_trackbed,
            );
            // and where it would need a large cut or fill over the solved ground
            if let Some(track) = rail_track.as_ref() {
                let (more, found) = trackbed_cuts(
                    &rails,
                    &is_trackbed,
                    &first_rails,
                    &track.piece_stretches(),
                    base,
                    &|_| None,
                );
                rail_spans.extend(more);
                trackbed_cut_found.extend(found);
            }
            rail_spans = naves_core::water::bridges::join_rail_spans(
                &added.rails,
                rail_spans,
                &rails,
                catalog,
            );
            if !rail_spans.is_empty() {
                let before: BTreeSet<String> =
                    rails.stretches.iter().map(|s| s.id.clone()).collect();
                rails = naves_core::roadnet::rails_with_bridge_spans(&rails, &rail_spans);
                // the parts cut out of an abandoned line (by the earthwork it would need) are interrupted, no bridge
                let cut: Vec<String> = rails
                    .stretches
                    .iter()
                    .filter(|s| s.bridge && !before.contains(&s.id) && is_trackbed(s))
                    .map(|s| s.id.clone())
                    .collect();
                rails.interrupted.extend(cut);
                let roads = RailRoads::from_graph(&widened, &rails, base).with_platforms(
                    &widened,
                    &rails,
                    (o.nodes, o.platforms, features),
                );
                let track = place_rails_again(
                    features,
                    o.industrial,
                    &rails,
                    &strict_nodes(&rails, o.nodes),
                    catalog,
                    map_m,
                    &road_lines,
                    &roads,
                );
                rails = track.rails.clone();
                rail_track = Some(carry_widening(rail_track.take(), track));
            }
        }
        (decided, separations, rail_spans)
    };
    if let Some(track) = rail_track.as_mut() {
        track.violations.append(&mut trackbed_cut_found);
    }
    // every bridge of the roads is cut in one go, so that the ids of the pieces are counted once
    let dips_at: Vec<usize> = (0..decided.len())
        .filter(|&i| decided.get(i).is_some_and(|d| d.2.is_some()))
        .collect();
    let dip_spans: Vec<_> = decided.iter().filter_map(|d| d.2.clone()).collect();
    let cut = naves_core::water::bridges::cut_roads(&widened, &rivers, &dip_spans, &separations);
    // a dip that is left alone over a causeway is not bridged
    for index in cut.dropped.iter().filter_map(|&d| dips_at.get(d)) {
        if let Some((dip, action, _)) = decided.get_mut(*index) {
            *action = if dip.over_water {
                DipAction::Report
            } else {
                DipAction::Fill
            };
        }
    }
    let first_round: Vec<(Dip, DipAction)> = decided.into_iter().map(|d| (d.0, d.1)).collect();
    let spans_left = !(dip_spans.len() == cut.dropped.len()
        && separations.is_empty()
        && rivers.spans.is_empty());
    // the class of a level crossing is read on the lines the water has not cut
    stop.check()?;
    let uncut = water.as_ref().map(|_| join_rails(&widened, &crossed_rails));
    let mut refused_roads = rivers.refused.clone();
    let mut lines = lines;
    let mut bridges = bridges;
    let mut river_bridges = false;
    let (graph, mut placed, rail_strips, dips, placed_twice, banks) =
        if !spans_left && rail_spans.is_empty() {
            (
                widened.clone(),
                first,
                first_rails,
                first_round.clone(),
                false,
                banks,
            )
        } else {
            let _span = tracing::debug_span!("stage.place_twice").entered();
            progress(if rivers.spans.is_empty() {
                "Placing the roads again with bridges over the dips"
            } else {
                "Placing the roads again with bridges over the dips and the rivers"
            });
            let graph = match water.as_ref() {
                Some(plan) => {
                    let (graph, fits) = fit_river_bridges(
                        plan,
                        &cut.cut,
                        &rails,
                        catalog,
                        base,
                        &BridgeWater {
                            lines: &water_as_built,
                            in_water: &water_test(lakes, frame),
                            upper: &[],
                        },
                        &levelled,
                        (&rivers, &mut refused_roads),
                    );
                    river_bridges = !fits.is_empty();
                    lines.extend(fits.iter().filter_map(|fit| fit.line.clone()));
                    bridges.extend(fits);
                    bridges.sort_by(|a, b| a.stretch.cmp(&b.stretch));
                    graph
                }
                None => cut.cut.graph,
            };
            // the road left of an embankment that was cut stays held to its line
            for line in &mut lines {
                let more: Vec<String> = cut
                    .cut
                    .roads
                    .iter()
                    .filter(|(id, _)| line.stretches.contains(*id))
                    .flat_map(|(_, pieces)| pieces.iter().cloned())
                    .collect();
                line.stretches.extend(more);
            }
            // a span splits a stretch and adds nodes; an entry's node stays as it is, and a bridge line's stretches keep
            // their ids (the part before a span keeps the id of the stretch it was cut from; the part after it is
            // `<id>/after<n>`, and a rail's stretch is cut the same way). A tie of the stretch it was cut from would
            // find no joint there, so the ties are made again from the lines as they are placed now
            let banks = bank_ties_of(&graph, &rails);
            // the panel rows over water that Náves added may move their ends to where the roads reach
            let added_bridges: BTreeSet<String> = bridges
                .iter()
                .filter(|fit| fit.added)
                .map(|fit| fit.stretch.clone())
                .collect();
            let (placed, rail_strips) = place_once_rails_shared(
                &graph,
                catalog,
                base,
                surfaces,
                &entries,
                &lines,
                &levelled,
                rail_track
                    .as_ref()
                    .zip(rail_options)
                    .map(|(track, o)| RailInput {
                        rails: &rails,
                        chains: &track.chains,
                        max_grade: o.max_grade,
                        branch_ties: &track.branch_ties,
                        nodes: o.nodes,
                        uncut: uncut.as_ref(),
                    }),
                &banks,
                water_at.as_ref(),
                &added_bridges,
                None,
            )?;
            // the dips that are left cannot be bridged any more
            let left = dips(&graph, &placed, false)
                .into_iter()
                .map(|d| (d.0, d.1))
                .collect();
            (graph, placed, rail_strips, left, true, banks)
        };
    if let Some(track) = rail_track.as_mut() {
        track.solved(rail_strips);
        // a piece left out on a road whose track stands well above or below the road there is kept (R65)
        track.keep_pieces_off_the_road_profile(&placed.net, &placed.profiles.strips);
        if let Some(o) = rail_options {
            track.check_grades(o.max_grade, &[]);
        }
        // the level crossings of the final graph get their block and barriers; the other crossings are told
        if let Some(o) = rail_options {
            let joined = join_rails(&graph, &rails);
            track.set_points(&joined, o.nodes, o.platforms, features);
            track
                .violations
                .extend(false_crossing_violations(&graph, &rails));
            let crossings = classify_crossings_of(
                &joined,
                uncut.as_ref(),
                base,
                o.nodes,
                &placed.junctions.points,
            );
            track.set_crossings(
                &joined,
                &crossings,
                catalog,
                Some((&placed.net, &placed.profiles.strips)),
            );
        }
    }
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
    let marked = if river_bridges { &graph } else { &widened };
    // a rail under a bridge is looked for among the pieces of the track as well
    if let Some(track) = rail_track.as_ref().filter(|t| !t.chains.is_empty()) {
        let mut pieces = placed.net.roads.clone();
        pieces.extend(track.chains.iter().flatten().cloned());
        mark_placed(
            &mut placed.net.bridge_fits,
            &pieces,
            &join_rails(marked, &rails),
        );
    } else {
        mark_placed(&mut placed.net.bridge_fits, &placed.net.roads, marked);
    }
    drop(water_at);
    if let Some(plan) = water.as_mut() {
        let joined: Vec<Vec<String>> = placed
            .net
            .bridge_fits
            .iter()
            .map(|fit| fit.stretches.clone())
            .collect();
        take_spans(
            plan,
            &widened,
            &crossed_rails,
            &built_decks(&placed.net.roads, rail_track.as_ref()),
            &joined,
            &refused_roads
                .iter()
                .chain(&added.refused)
                .cloned()
                .collect::<Vec<_>>(),
            features,
            cell_m,
            progress,
        );
    }
    Ok(RoadPlan {
        graph,
        placed,
        first_round,
        dips,
        placed_twice,
        corridor,
        rails,
        rail_track,
        banks,
        water,
    })
}

/// The rail track pieces of the build and what was found placing and solving them.
#[derive(Debug, Clone, Default)]
pub struct RailTrack {
    /// The pieces as generated objects, in the order of the stretches and their slots.
    pub objects: Vec<GeneratedObject>,
    /// The `rail_gap` findings: a stretch that no track set can follow.
    pub violations: Vec<Violation>,
    /// The pieces as road pieces for the height solve, one chain per unbroken run of track
    /// ([`naves_core::roadplace::rail_chains`]).
    pub chains: Vec<Vec<PlacedRoad>>,
    /// The stretches that start or end at the branch end of a turnout, with the stretch that carries it
    /// ([`naves_core::profile::turnout_ties`]): the height solve holds them at one height there.
    pub branch_ties: Vec<LevelTie>,
    /// The solved profile of every chain: its `slots` index the pieces of `chains`, chain after chain.
    pub strips: Vec<RoadStrip>,
    /// The solved height and grade of every piece, by the id of its object.
    pub levels: BTreeMap<ObjectId, RailLevel>,
    /// The bed of every railway stretch that is not a tunnel: what the terrain is shaped and painted for.
    pub beds: Vec<RailBed>,
    /// Where a rail crosses a road level: the crossing block and the barriers are made from these.
    pub sites: Vec<CrossingSite>,
    /// The level crossings inside a junction piece whose tie was kept: no block, the road at the rail heads (R58).
    junction_sites: Vec<CrossingSite>,
    /// The rail bridge objects and how far their track surface lies above the model's origin
    /// ([`naves_core::rail::bridge_deck_y`]): the object stands that much below the profile and is pitched with it.
    pub deck_offsets: BTreeMap<ObjectId, f64>,
    /// The rail objects that lie turned round (the far end of a bridge, a curve piece laid the other way up the
    /// line: the model's front points against the travel), whose tilt is the grade's with the other sign.
    pub turned: BTreeSet<ObjectId>,
    /// The roads that platforms and the railway keep their room from (the roads never move).
    neighbours: Vec<naves_core::railclear::Neighbour>,
    /// The pieces of track (stretch and index in it) that stand on a road and are left out (R63): no bed is shaped under them.
    on_road: BTreeSet<(String, u32)>,
    /// The pieces of `on_road` as they would have been made, kept for [`RailTrack::keep_pieces_off_the_road_profile`].
    left_out: BTreeMap<(String, u32), LeftOutPiece>,
    /// The runs of pieces on a road, left out or kept (R65): what `rail_piece_on_road` tells ([`RailTrack::on_road_findings`]).
    on_road_runs: Vec<OnRoadRun>,
    /// Every level crossing that was found, before the heights are checked: `sites` are the ones that keep one.
    candidates: Vec<CrossingCandidate>,
    /// The rail stretches as the objects of their points are placed on them (indexed like the graph the points were found
    /// in, [`RailTrack::set_points`]).
    point_lines: Vec<naves_core::rail::RailLine>,
    /// The signals, buffer stops, stations, halts and stops on the rail stretches.
    points: Vec<naves_core::railgraph::RailPointAt>,
    /// The `railway=platform` ways in map metres.
    platforms: Vec<Vec<(f64, f64)>>,
    /// The crossings of a road and a rail that are not level: a road over a rail, a rail over a road
    /// ([`RailCrossing::RailOver`] with `bridge: false` is where the rail bridge stage has to build one).
    pub separations: Vec<RailCrossing>,
    /// Whether the stretch was fitted with the small set (`true`) or the standard one, by stretch id: the set chosen for
    /// each stretch that got track pieces or a bridge.
    pub sets: BTreeMap<String, bool>,
    /// The stretches that got track pieces or a bridge in the first placement, by their id before any cut into bridge spans:
    /// what a placement after a cut is judged on for `rail_stretch_lost` (empty in the first placement itself).
    pub first_carried: BTreeSet<String>,
    /// How many pieces (track and bridge models) were placed.
    pub piece_count: usize,
    /// How many stretches got a chain of bridge models.
    pub bridge_count: usize,
    /// How many platforms were laid beside the track.
    pub platforms_made: usize,
    /// The platforms that were left out for lack of room, as findings (`corridor_exception`): the roads beside the
    /// platform's track could not be moved far enough to make its room (spec 5.5, plan Task 16).
    platform_violations: Vec<Violation>,
    /// The railway stretches whose platform was left out (see `platform_violations`), by the id of the stretch it lies
    /// beside: the corridor step's runs around them are the platform's.
    platform_dropped: Vec<String>,
    /// The railway points on a moved line too far from it to be made, as findings (`rail_point_lost`).
    point_violations: Vec<Violation>,
    /// The length of the lines of the stretches that carry pieces of track or bridge (not a trackbed, not a tunnel, not one
    /// that was left out or clipped away), in metres.
    pub track_m: f64,
    /// The length of the lines of the stretches that are a trackbed only, in metres.
    pub trackbed_m: f64,
    /// How many tight curves were widened outward before the fit.
    pub widened_curves: usize,
    /// How many tight curves could not be widened to the radius of the set (left to the fallbacks).
    pub widen_unreached: usize,
    /// The furthest a widened line lies from the line of OpenStreetMap, in metres.
    pub widen_max_move_m: f64,
    /// The runs closer to a road than the clearance on the lines of OpenStreetMap.
    pub clearance_before: Vec<ClearanceRun>,
    /// What is still short of the clearance after the move: one entry for each run of a stretch beside a road.
    pub clearance: Vec<ClearanceRun>,
    /// The railways as they were placed: the rail stretches with the lines that tight curves were widened to. Every later
    /// stage that reads the railways (signals, platforms, crossings, bridge spans, the height solves) takes them from here,
    /// not from the lines of OpenStreetMap.
    pub rails: naves_core::roadnet::Rails,
}

/// A run of a railway stretch that is closer to a road than the clearance: where it is worst and by how much.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ClearanceRun {
    /// The railway stretch.
    pub stretch: String,
    /// The id of the road.
    pub road: String,
    /// Where the run is worst.
    pub at: (f64, f64),
    /// The distance from the track centre to the road's edge there, in metres.
    pub distance_m: f64,
    /// How much short of the clearance, in metres.
    pub shortfall_m: f64,
    /// The length of the run in metres.
    pub length_m: f64,
    /// What the run lacks in all, in square metres: the shortfall times the length of the line, summed over the run.
    pub summed_m2: f64,
    /// Where the run starts along the line of its stretch, in metres from that line's start: what the exception part of
    /// the corridor step that covers it is cut with ([`cut_clearance_run`]).
    pub from_m: f64,
    /// Where the run ends along that line, in metres.
    pub to_m: f64,
}

/// The runs of the stretches of `rails` that are closer to a road of `around` (`ids` name the roads) than the room `targets` fixed
/// for each stretch on its line as it was (ruling R51); a stretch with no targets (an abandoned line, a bridge, a tunnel: a trackbed
/// ranks below the roads) is not looked at.
fn clearance_table(
    rails: &naves_core::roadnet::Rails,
    around: &naves_core::railclear::Surroundings,
    ids: &[String],
    targets: &BTreeMap<String, naves_core::railclear::Targets>,
) -> Vec<ClearanceRun> {
    let mut out = Vec::new();
    for stretch in &rails.stretches {
        let Some(targets) = targets.get(&stretch.id) else {
            continue;
        };
        let found = naves_core::railclear::shortfalls_against(&stretch.points, targets, around);
        let mut road_ids: Vec<usize> = found.iter().map(|f| f.road).collect();
        road_ids.sort_unstable();
        road_ids.dedup();
        for road in road_ids {
            let mine: Vec<_> = found.iter().filter(|f| f.road == road).collect();
            // a run is a part of the line whose samples follow each other (the samples are 4 m apart at most)
            let mut runs: Vec<Vec<&naves_core::railclear::Shortfall>> = Vec::new();
            for f in mine {
                match runs.last_mut() {
                    Some(run)
                        if run.last().is_some_and(|l| {
                            (l.at.0 - f.at.0).hypot(l.at.1 - f.at.1)
                                < naves_core::railclear::STEP_M * 1.5
                        }) =>
                    {
                        run.push(f);
                    }
                    _ => runs.push(vec![f]),
                }
            }
            for run in runs {
                let Some(worst) = run
                    .iter()
                    .max_by(|a, b| a.shortfall_m.total_cmp(&b.shortfall_m))
                else {
                    continue;
                };
                let all: Vec<naves_core::railclear::Shortfall> = run.iter().map(|f| **f).collect();
                // the run's extent along the stretch: from the start of its first sample to the end of its last
                let (first, last) = match (run.first(), run.last()) {
                    (Some(first), Some(last)) => (**first, **last),
                    _ => continue,
                };
                let along = |sample: &naves_core::railclear::Shortfall| {
                    naves_core::rail::along_line(&stretch.points, sample.at)
                };
                let (start, end) = (
                    along(&first) - first.length_m / 2.0,
                    along(&last) + last.length_m / 2.0,
                );
                out.push(ClearanceRun {
                    stretch: stretch.id.clone(),
                    road: ids.get(road).cloned().unwrap_or_default(),
                    at: worst.at,
                    distance_m: worst.distance_m,
                    shortfall_m: worst.shortfall_m,
                    length_m: run.iter().map(|f| f.length_m).sum(),
                    summed_m2: naves_core::railclear::summed(&all),
                    from_m: start.min(end),
                    to_m: start.max(end),
                });
            }
        }
    }
    out
}

/// What is still short on the lines `widened` as they were placed (see [`clearance_table`]), measured as the table before.
fn clearance_after(
    widened: &naves_core::roadnet::Rails,
    roads: &RailRoads,
    targets: &BTreeMap<String, naves_core::railclear::Targets>,
) -> Vec<ClearanceRun> {
    // with the zones of the crossings of the lines as OpenStreetMap has them, as the table before (R61): a placed line that cuts
    // a road it did not cross is short along it, not excused by a crossing of its own
    clearance_table(widened, &roads.around, &roads.ids, targets)
}

/// A road near a railway line: its index, the road, and the crossings of the line with it and their reach.
type NearRoad<'a> = (
    usize,
    &'a naves_core::railclear::Neighbour,
    Vec<((f64, f64), f64)>,
);

/// For each piece of `pieces` (the track of a stretch whose line is `line`), the road of `roads` (by index) it stands on outside a
/// level crossing, if any (R63, R65): its centre line runs inside the road's surface (closer to the road's centre line than its
/// half width) over [`ON_ROAD_MIN_M`], or over a quarter of a shorter piece. A piece that comes within [`ON_ROAD_CLEAR_OF_M`] of a
/// level crossing of the line (a crossing with any road, [`naves_core::railclear::crossing_spans`]) or of one of `bridge_ends`
/// (the ends of the rail bridges) is on none.
fn pieces_on_road(
    pieces: &[naves_core::roadfit::FitPiece],
    line: &[(f64, f64)],
    roads: &RailRoads,
    bridge_ends: &[(f64, f64)],
) -> Vec<Option<usize>> {
    use naves_core::rail::RAIL_ON_ROAD_REACH_M;
    let all = roads.around.roads();
    let near: Vec<NearRoad<'_>> = all
        .iter()
        .enumerate()
        .take(roads.road_count)
        .filter(|(_, road)| {
            // only a road that comes near the line at all
            road.line.iter().any(|p| {
                naves_core::railclear::distance_to(*p, line)
                    .is_some_and(|d| d < road.half_width + RAIL_ON_ROAD_REACH_M + 50.0)
            }) || line.iter().any(|p| {
                naves_core::railclear::distance_to(*p, &road.line)
                    .is_some_and(|d| d < road.half_width + RAIL_ON_ROAD_REACH_M)
            })
        })
        .map(|(i, road)| {
            (
                i,
                road,
                naves_core::railclear::crossing_spans(line, road, RAIL_ON_ROAD_REACH_M + 1.0),
            )
        })
        .collect();
    // the level crossings of the line: where it crosses a road as a road crosses a railway
    let sites: Vec<(f64, f64)> = near
        .iter()
        .flat_map(|(_, _, spans)| spans.iter().map(|(q, _)| *q))
        .collect();
    pieces
        .iter()
        .map(|piece| {
            let (a, b) = ((piece.start.x, piece.start.y), (piece.end.x, piece.end.y));
            let length = (b.0 - a.0).hypot(b.1 - a.1);
            // the piece's centre line in samples of half a metre at most, each standing for its share of the length
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "the half metres of one piece of track, clamped to a sane count"
            )]
            let steps = (length / ON_ROAD_STEP_M).ceil().clamp(1.0, 400.0) as u32;
            let share = length / f64::from(steps);
            let samples: Vec<(f64, f64)> = (0..steps)
                .map(|k| {
                    let t = (f64::from(k) + 0.5) / f64::from(steps);
                    (a.0 + t * (b.0 - a.0), a.1 + t * (b.1 - a.1))
                })
                .collect();
            // never on a road near a level crossing of the line (with the roads that start at the junction behind it) or next to the
            // end of a rail bridge (R65)
            let ends = [a, b];
            if ends.iter().chain(&samples).any(|p| {
                sites
                    .iter()
                    .chain(bridge_ends)
                    .any(|q| (q.0 - p.0).hypot(q.1 - p.1) <= ON_ROAD_CLEAR_OF_M)
            }) {
                return None;
            }
            // on a road: the centre line inside its surface over 4 m, or over a quarter of a shorter piece (R65)
            let needed = ON_ROAD_MIN_M.min(length / 4.0);
            near.iter().find_map(|(i, road, _)| {
                let inside = samples
                    .iter()
                    .filter(|p| {
                        naves_core::railclear::distance_to(**p, &road.line)
                            .is_some_and(|d| d < road.half_width)
                    })
                    .count();
                #[expect(
                    clippy::cast_precision_loss,
                    reason = "a count of half metres of one piece, far below 2^52"
                )]
                let inside_m = inside as f64 * share;
                (inside > 0 && inside_m >= needed - 1e-9).then_some(*i)
            })
        })
        .collect()
}

/// The step of the samples along a piece of track that [`pieces_on_road`] measures, in metres.
const ON_ROAD_STEP_M: f64 = 0.5;

/// How far from a level crossing of its line or from the end of a rail bridge a piece of track is never on a road, in metres (R65).
const ON_ROAD_CLEAR_OF_M: f64 = 15.0;

/// How long a piece's centre line must run inside a road's surface for the piece to be on the road, in metres (R65); a piece
/// shorter than four times this needs a quarter of its length.
const ON_ROAD_MIN_M: f64 = 4.0;

/// A run of pieces of one railway stretch on a road (see [`pieces_on_road`]).
#[derive(Debug, Clone, PartialEq)]
struct OnRoadRun {
    /// The railway stretch.
    stretch: String,
    /// The road (by index) its first piece stands on.
    road: usize,
    /// The id of that road.
    road_name: String,
    /// The first and the last piece of the run, by index in the stretch.
    first: usize,
    last: usize,
    /// The length of the run's pieces, in metres.
    metres: f64,
    /// Where its first piece stands.
    at: (f64, f64),
    /// Whether its pieces are left out: a run of at most [`ON_ROAD_RUN_MAX`] pieces, or one that reaches a dead end of the line;
    /// a longer run is kept (and told).
    left_out: bool,
    /// How many of the pieces of a run that is left out were kept after the solve: their track stands more than
    /// [`ON_ROAD_PROFILE_APART_M`] above or below the road ([`RailTrack::keep_pieces_off_the_road_profile`]).
    kept: usize,
}

/// A piece of track left out on a road (see [`OnRoadRun`]): its object, whether it lies turned round, the road and where its
/// height is compared with the road's after the solve (its start, its origin, its end).
#[derive(Debug, Clone, PartialEq)]
struct LeftOutPiece {
    object: GeneratedObject,
    turned: bool,
    road: String,
    samples: Vec<(f64, f64)>,
}

/// How far the solved track may stand above or below a road's surface for a piece of it to be on the road, in metres (R65): a
/// piece further apart is kept.
const ON_ROAD_PROFILE_APART_M: f64 = 1.0;

/// The longest run of pieces on a road that is left out (R65); a longer one is kept, unless it reaches a dead end of the line.
const ON_ROAD_RUN_MAX: usize = 3;

/// How far from a dead end of the line the outer end of a run's outer piece may lie for the run to reach it, in metres.
const DEAD_END_REACH_M: f64 = 10.0;

/// The runs of consecutive pieces of `pieces` that `on_road` marks as on a road (see [`pieces_on_road`]), and which of them are
/// left out (R65): a run of at most [`ON_ROAD_RUN_MAX`] pieces, or one whose outer piece ends within [`DEAD_END_REACH_M`] of one of
/// `dead_ends` (the ends of the railway lines that no other track goes on from). The stretch of the runs is left empty.
fn on_road_runs(
    pieces: &[naves_core::roadfit::FitPiece],
    on_road: &[Option<usize>],
    dead_ends: &[(f64, f64)],
) -> Vec<OnRoadRun> {
    let near_end = |p: &naves_core::roadfit::Pose| {
        dead_ends
            .iter()
            .any(|q| (q.0 - p.x).hypot(q.1 - p.y) <= DEAD_END_REACH_M)
    };
    let mut out = Vec::new();
    let mut k = 0;
    while k < on_road.len() {
        let Some(road) = on_road.get(k).copied().flatten() else {
            k += 1;
            continue;
        };
        let first = k;
        while on_road.get(k).copied().flatten().is_some() {
            k += 1;
        }
        let last = k - 1;
        let run = pieces.get(first..=last).unwrap_or_default();
        let metres = run
            .iter()
            .map(|p| (p.end.x - p.start.x).hypot(p.end.y - p.start.y))
            .sum();
        let at_dead_end = (first == 0 && pieces.first().is_some_and(|p| near_end(&p.start)))
            || (last + 1 == pieces.len() && pieces.last().is_some_and(|p| near_end(&p.end)));
        out.push(OnRoadRun {
            stretch: String::new(),
            road,
            road_name: String::new(),
            first,
            last,
            metres,
            at: run.first().map_or((0.0, 0.0), |p| (p.origin.x, p.origin.y)),
            left_out: last + 1 - first <= ON_ROAD_RUN_MAX || at_dead_end,
            kept: 0,
        });
    }
    out
}

/// A stretch of a railway line from `.0` to `.1` metres along it.
type Extent = (f64, f64);

/// The extents along its stretch of the run of pieces `run` that the `corridor_exception` findings carry, merged and in order
/// (spec 5.5, plan Task 16, fix rounds 1 and 2).
///
/// A finding carries the extent of the exception part it is cut with ([`cut_clearance_run`], the very cut [`clearance_findings`]
/// makes the findings from, and the part's note [`track_on_road_note`] is written for), so the run of pieces is cut with the
/// same parts: the extents of the run that lie inside such a part of a run of the same stretch and road. A platform's run is
/// none. Without the report, or with a stretch that is not among `rails`, nothing is carried: track on a road never vanishes.
/// Returns the run's own extent `(from, to)` and the carried ones.
fn carried_extents(
    run: &OnRoadRun,
    corridor: Option<&crate::corridor_stage::CorridorReport>,
    clearance: &[ClearanceRun],
    rails: &naves_core::roadnet::Rails,
) -> Option<(Extent, Vec<Extent>)> {
    let stretch = rails.stretches.iter().find(|s| s.id == run.stretch)?;
    let from = naves_core::rail::along_line(&stretch.points, run.at);
    let to = from + run.metres;
    let Some(report) = corridor else {
        return Some(((from, to), Vec::new()));
    };
    let mut parts: Vec<(f64, f64)> = Vec::new();
    for c in clearance
        .iter()
        .filter(|c| !c.road.starts_with(PLATFORM_OF))
        .filter(|c| {
            c.stretch == run.stretch
                && crate::corridor_stage::way_of(&c.road)
                    == crate::corridor_stage::way_of(&run.road_name)
        })
    {
        for piece in cut_clearance_run(c, report, rails) {
            if let PieceCause::Part {
                from_m: start,
                to_m: end,
                ..
            } = piece.cause
            {
                let (start, end) = (start.min(end).max(from), start.max(end).min(to));
                if end > start {
                    parts.push((start, end));
                }
            }
        }
    }
    parts.sort_by(|x, y| x.0.total_cmp(&y.0));
    let mut merged: Vec<(f64, f64)> = Vec::new();
    for (start, end) in parts {
        match merged.last_mut() {
            Some(last) if start <= last.1 => last.1 = last.1.max(end),
            _ => merged.push((start, end)),
        }
    }
    Some(((from, to), merged))
}

/// A rest of a run of pieces shorter than this is rounding (the note's own tolerance), not a part of the run no cause
/// holds, in metres. The rests next to a part that are a defect of no cause of their own are joined to the part by
/// [`joined_parts`] already, before the run of pieces is cut with it, so that no tolerance of the metres beyond it is made here
/// (review M1 of B3b: a rest of up to 10 m taken for the part's left 5 m of a 15 m run in no finding).
const OPEN_ROUNDING_M: f64 = 0.5;

/// The extents of a run of pieces that no exception part carries, in order, each longer than [`OPEN_ROUNDING_M`]. Where
/// the stretch is not found the whole run is open, at its first piece.
fn open_extents(
    run: &OnRoadRun,
    corridor: Option<&crate::corridor_stage::CorridorReport>,
    clearance: &[ClearanceRun],
    rails: &naves_core::roadnet::Rails,
) -> Vec<(f64, f64)> {
    let Some(((from, to), held)) = carried_extents(run, corridor, clearance, rails) else {
        return vec![(0.0, run.metres)];
    };
    let mut open: Vec<(f64, f64)> = Vec::new();
    let mut reached = from;
    for (start, end) in held {
        if start > reached {
            open.push((reached, start));
        }
        reached = reached.max(end);
    }
    if to > reached {
        open.push((reached, to));
    }
    open.retain(|(start, end)| end - start > OPEN_ROUNDING_M);
    open
}

/// The metres of a run of pieces that no exception part carries, and the place of the largest open extent (its middle on the
/// line of the stretch; the first piece where the stretch is not found).
fn open_m(
    run: &OnRoadRun,
    corridor: Option<&crate::corridor_stage::CorridorReport>,
    clearance: &[ClearanceRun],
    rails: &naves_core::roadnet::Rails,
) -> (f64, (f64, f64)) {
    let open = open_extents(run, corridor, clearance, rails);
    let metres = open.iter().map(|(start, end)| end - start).sum();
    let Some(stretch) = rails.stretches.iter().find(|s| s.id == run.stretch) else {
        return (metres, run.at);
    };
    let at = if open.len() == 1 && (metres - run.metres).abs() < 1e-6 {
        run.at
    } else {
        open.iter()
            .max_by(|x, y| (x.1 - x.0).total_cmp(&(y.1 - y.0)))
            .map_or(run.at, |(start, end)| {
                naves_core::rail::point_along(&stretch.points, f64::midpoint(*start, *end))
            })
    };
    (metres, at)
}

/// The `rail_piece_on_road` findings of the runs `runs`: one for each run, left out or kept, for the part of it that no
/// `corridor_exception` finding carries (see [`carried_m`]); the exception's message tells the track on the road it holds, once
/// (spec 5.5, plan Task 15). A run is carried only over the extent of a part its cause holds: the rest of it stays a
/// `rail_piece_on_road`, and track on a road never vanishes without a finding that names it.
fn on_road_findings(
    runs: &[OnRoadRun],
    corridor: Option<&crate::corridor_stage::CorridorReport>,
    clearance: &[ClearanceRun],
    rails: &naves_core::roadnet::Rails,
) -> Vec<Violation> {
    runs.iter()
        .filter_map(|run| {
            let (open, at) = open_m(run, corridor, clearance, rails);
            (open > 0.0).then_some((run, open, at))
        })
        .map(|(run, open, at)| {
            let count = run.last + 1 - run.first;
            let (road, stretch, metres) = (&run.road_name, &run.stretch, run.metres);
            let message = if !run.left_out {
                format!(
                    "{count} pieces of track ({metres:.0} m) of railway stretch {stretch} stand on road {road} outside a level \
                     crossing: too long a run to leave out, they are kept"
                )
            } else if run.kept >= count {
                format!(
                    "{count} piece(s) of track ({metres:.0} m) of railway stretch {stretch} run along road {road} but stand more \
                     than {ON_ROAD_PROFILE_APART_M} m above or below it: they are kept"
                )
            } else if run.kept > 0 {
                format!(
                    "{count} piece(s) of track ({metres:.0} m) of railway stretch {stretch} would stand on road {road} outside a \
                     level crossing: {} left out, {} kept (the track stands more than {ON_ROAD_PROFILE_APART_M} m above or below \
                     the road there)",
                    count - run.kept,
                    run.kept
                )
            } else {
                format!(
                    "{count} piece(s) of track ({metres:.0} m) of railway stretch {stretch} would stand on road {road} outside a \
                     level crossing: they are left out"
                )
            };
            let message = if open + 1e-6 < run.metres {
                format!(
                    "{message}; {open:.0} m of the run are held by no corridor_exception ({:.0} m are)",
                    run.metres - open
                )
            } else {
                message
            };
            Violation {
                rule: Rule::RailPieceOnRoad,
                at,
                message,
            }
        })
        .collect()
}

/// The `rail_point_lost` findings of the signals, buffer stops, stations, halts and stops of `lost`.
fn lost_point_findings(lost: &[naves_core::railgraph::LostPoint]) -> Vec<Violation> {
    use naves_core::railgraph::RailPointKind;
    lost.iter()
        .filter(|p| {
            matches!(
                p.kind,
                RailPointKind::Signal
                    | RailPointKind::BufferStop
                    | RailPointKind::Station
                    | RailPointKind::Halt
                    | RailPointKind::Stop
            )
        })
        .map(|p| Violation {
            rule: Rule::RailPointLost,
            at: p.point,
            message: format!(
                "railway {:?} node {} lies {:.1} m from its moved line, more than the {:.0} m a line is moved (away from a road, \
                 in a widened curve): it is not made",
                p.kind,
                p.node,
                p.moved_m,
                naves_core::railgraph::MOVED_REACH_M
            ),
        })
        .collect()
}

/// The `road_rail_conflict` findings of the bank ties the height solve gave up: two lines side by side stand further
/// apart in height than the slope between them takes (spec 6.2). The road could not come to the track's height, and the
/// site needs a hold, a limit or a detection that Task 16 of the plan adds.
/// The findings of what no real bridge can be (Task 16 B3c): a deck whose end stands higher above the original ground
/// `base` than the bridge can (`bridge_deck_far_from_ground`, see [`naves_core::bridgeground::decks_far_from_ground`]) and a
/// clearance far over what it should be (`bridge_clearance_implausible`). `rails` are the railways a road bridge may pass
/// over. They only report: the build is not changed.
fn plausibility_findings(
    roads: &Roads,
    rails: &naves_core::roadnet::Rails,
    base: &Heightmap,
) -> Vec<Violation> {
    let mut out = roads.catalog.as_ref().map_or_else(Vec::new, |catalog| {
        let spans = bridge_spans(&roads.net, &roads.profiles.strips, catalog, &roads.graph);
        let over = naves_core::roadnet::over_crossings(&roads.graph);
        // a panel grid's clearance over the roads and railways under it, `None` for a bridge that is no panel grid
        let panel = |id: &str| {
            let way = id.split('/').next().unwrap_or(id);
            let (index, bridge) = roads.graph.stretches.iter().enumerate().find(|(_, s)| {
                (s.id == id || s.id == way)
                    && matches!(
                        s.bridge_kind,
                        Some(naves_core::bridgekind::BridgeKind::Panels { .. })
                    )
            })?;
            let roads_under = over
                .iter()
                .filter(|c| c.upper == index)
                .filter_map(|c| roads.graph.stretches.get(c.lower))
                .map(|lower| naves_core::profile::clearance_wanted(bridge, lower));
            let rails_under = rails
                .stretches
                .iter()
                .filter(|rail| !rail.bridge && !rail.tunnel)
                .filter(|rail| {
                    !naves_core::roadnet::lines_cross_at(&bridge.points, &rail.points).is_empty()
                })
                .map(|rail| naves_core::profile::clearance_wanted(bridge, rail));
            Some(roads_under.chain(rails_under).fold(0.0, f64::max))
        };
        naves_core::validate::deck_far_violations(&naves_core::bridgeground::decks_far_from_ground(
            &spans, base, &panel,
        ))
    });
    out.extend(naves_core::validate::implausible_clearance_violations(
        &roads.profiles.clearances,
    ));
    out
}

/// The findings of the bank ties of a road and a track that the height solve gave up: the road cannot come to the track's
/// height there. The ties to water make none.
fn bank_tie_findings(excesses: &[naves_core::corridor::BankExcess]) -> Vec<Violation> {
    excesses
        .iter()
        .filter(|excess| !excess.water)
        .map(|excess| Violation {
            rule: Rule::RoadRailConflict,
            at: excess.at,
            message: naves_core::corridor::tie_conflict_message(excess),
        })
        .collect()
}

/// The findings of the runs that the move could not give their clearance: a `corridor_exception` where the corridor step
/// can name the cause of the run, and a `road_rail_conflict` where it cannot (spec 5.5, plan Task 15).
///
/// A run is cut into the pieces its causes explain and the pieces they do not ([`cut_clearance_run`], plan Task 16, fix
/// round 1): a part of the run that a cause holds is a `corridor_exception` of its own length and place, and every uncovered
/// rest is a `road_rail_conflict` of its own, so that a 146 m run whose crossing is held over 20 m of it is one 20 m
/// exception beside 126 m of conflict. `rails` is what the run's extent is cut on.
fn clearance_findings(
    runs: &[ClearanceRun],
    corridor: Option<&crate::corridor_stage::CorridorReport>,
    on_road: &[OnRoadRun],
    rails: &naves_core::roadnet::Rails,
) -> Vec<Violation> {
    let mut out: Vec<Violation> = Vec::new();
    for run in runs {
        let Some(report) = corridor else {
            out.push(conflict_finding(run, run.at, run.length_m));
            continue;
        };
        // a platform without its room is told by the platform itself (it is not made), with the room it lacks; the runs of
        // the tracks around it are the platform's as well, and the step names the cause (`Cause::Platform`, plan Task 16)
        for piece in cut_clearance_run(run, report, rails) {
            out.push(match piece.cause {
                PieceCause::None => conflict_finding(run, piece.at, piece.length_m),
                PieceCause::Platform(own) => Violation {
                    rule: Rule::CorridorException,
                    at: piece.at,
                    message: platform_exception_message(run, &own),
                },
                PieceCause::Part {
                    exception,
                    from_m,
                    to_m,
                } => {
                    // the part's own length and place, with the rest of the exception as the step found it
                    let mut part = exception.clone();
                    part.run.from_m = from_m;
                    part.run.to_m = to_m;
                    part.run.length_m = piece.length_m;
                    part.run.at = piece.at;
                    Violation {
                        rule: Rule::CorridorException,
                        at: piece.at,
                        message: format!(
                            "{}{}",
                            part.message(&report.ids),
                            track_on_road_note(run, (from_m, to_m), on_road, rails)
                        ),
                    }
                }
            });
        }
    }
    out
}

/// The `corridor_exception` findings of the roads that are still short of the room of an abandoned trackbed after the step: the
/// trackbed stays where it is drawn (spec 5.2), so the road has slack there and the finding names the trackbed as the holder.
fn trackbed_findings(report: Option<&crate::corridor_stage::CorridorReport>) -> Vec<Violation> {
    let Some(report) = report else {
        return Vec::new();
    };
    let is_trackbed = |index: usize| {
        report
            .ids
            .get(index)
            .is_some_and(|(_, id)| report.trackbeds.contains(id))
    };
    report
        .exceptions
        .iter()
        .filter(|exception| is_trackbed(exception.run.a) || is_trackbed(exception.run.b))
        .map(|exception| Violation {
            rule: Rule::CorridorException,
            at: exception.run.at,
            message: exception.message(&report.ids),
        })
        .collect()
}

/// What covers a piece of a clearance run ([`cut_clearance_run`]): the cause the corridor step names for it, if any.
pub enum PieceCause<'a> {
    /// No cause of the corridor step holds the piece: it is a `road_rail_conflict`.
    None,
    /// An exception part of the step holds the piece, from `from_m` to `to_m` along the line of the run's stretch.
    Part {
        /// The part of the exception, as the step found it on its own run of the same pair.
        exception: &'a naves_core::corridor::Exception,
        /// Where the part starts along the line of the run's stretch, in metres from that line's start.
        from_m: f64,
        /// Where it ends along that line, in metres.
        to_m: f64,
    },
    /// The piece is a run of another track against the platform of `own`, which is not placed.
    Platform(String),
}

/// A piece of a clearance run, after the parts its causes hold are cut out of it ([`cut_clearance_run`]).
pub struct ClearancePiece<'a> {
    /// Where the piece lies, in map metres: the place along the middle of it.
    pub at: (f64, f64),
    /// The length of the piece, in metres.
    pub length_m: f64,
    /// What covers the piece.
    pub cause: PieceCause<'a>,
}

/// Cuts a clearance run into the pieces the corridor step's causes explain and the pieces they do not (plan Task 16, fix
/// round 1), in the order they lie along the stretch.
///
/// The parts of the step's exceptions of the run's pair that overlap the run's own extent along its stretch are
/// [`PieceCause::Part`]s with their own length and place; every uncovered rest is a [`PieceCause::None`], and the build tells
/// it as a `road_rail_conflict` (`clearance_findings`). No metre of the run is covered twice
/// (`CorridorReport::overlaps`).
///
/// A run against a platform of another track is not cut: it is the platform's whole where the platform is not placed
/// ([`PieceCause::Platform`]) and no piece at all where it is (the platform is made, and the track's room beside it is not
/// short).
///
/// A run whose stretch is not among `rails` is explained as a whole, as it was before fix round 1: without the line there is
/// nothing to cut it with, and a caller that cannot give the rails is not told that every run is unexplained. A run of no
/// extent stays one piece with no cause.
#[must_use]
pub fn cut_clearance_run<'a>(
    run: &ClearanceRun,
    report: &'a crate::corridor_stage::CorridorReport,
    rails: &naves_core::roadnet::Rails,
) -> Vec<ClearancePiece<'a>> {
    if let Some(own) = run.road.strip_prefix(PLATFORM_OF) {
        if !report.platform_not_placed(own) {
            return Vec::new();
        }
        return vec![ClearancePiece {
            at: run.at,
            length_m: run.length_m,
            cause: PieceCause::Platform(own.to_owned()),
        }];
    }
    let unstuck = || {
        vec![ClearancePiece {
            at: run.at,
            length_m: run.length_m,
            cause: PieceCause::None,
        }]
    };
    let Some(stretch) = rails
        .stretches
        .iter()
        .find(|stretch| stretch.id == run.stretch)
    else {
        // nothing to cut it with (a report read without the rails): the run is explained as a whole, as it was before fix
        // round 1, so that a caller that cannot cut is not told every run is unexplained
        return match report.explains(&run.stretch, &run.road, run.at, run.length_m) {
            Some(exception) => vec![ClearancePiece {
                at: run.at,
                length_m: exception.run.length_m,
                cause: PieceCause::Part {
                    exception,
                    from_m: exception.run.from_m,
                    to_m: exception.run.to_m,
                },
            }],
            None => unstuck(),
        };
    };
    let line = &stretch.points;
    let place =
        |from_m: f64, to_m: f64| naves_core::rail::point_along(line, f64::midpoint(from_m, to_m));
    let (lo, hi) = (run.from_m.min(run.to_m), run.from_m.max(run.to_m));
    // a run of no extent is cut with nothing: the nearest tolerance would tell it apart into slivers
    if hi - lo <= 1e-6 {
        return unstuck();
    }
    let mut out: Vec<ClearancePiece<'_>> = Vec::new();
    let mut covered = lo;
    for (exception, from_m, to_m) in report.overlaps(&run.stretch, &run.road, line, lo, hi) {
        if from_m - covered > 1e-6 {
            out.push(ClearancePiece {
                at: place(covered, from_m),
                length_m: from_m - covered,
                cause: PieceCause::None,
            });
        }
        out.push(ClearancePiece {
            at: place(from_m, to_m),
            length_m: to_m - from_m,
            cause: PieceCause::Part {
                exception,
                from_m,
                to_m,
            },
        });
        covered = to_m;
    }
    if hi - covered > 1e-6 {
        out.push(ClearancePiece {
            at: place(covered, hi),
            length_m: hi - covered,
            cause: PieceCause::None,
        });
    }
    if out.is_empty() {
        return unstuck();
    }
    joined_parts(out, line)
}

/// [`cut_clearance_run`]'s pieces with the rests that are no defect of their own joined to the part beside them: a rest of at
/// most [`crate::corridor_stage::EXCEPTION_REST_JOIN_M`] metres that touches a part is the part's, because the corridor step
/// measures its run on its own samples and the track's clearance on the planned line, so the edges of the two do not fall on
/// the same metre. A longer rest is a run no cause holds, and so is one with no part beside it.
fn joined_parts<'a>(
    pieces: Vec<ClearancePiece<'a>>,
    line: &[(f64, f64)],
) -> Vec<ClearancePiece<'a>> {
    let keep = |pieces: &mut Vec<ClearancePiece<'a>>, piece: ClearancePiece<'a>| {
        if matches!(piece.cause, PieceCause::None)
            && piece.length_m <= crate::corridor_stage::EXCEPTION_REST_JOIN_M
            && let Some(last) = pieces.last_mut()
            && let PieceCause::Part { to_m, .. } = &mut last.cause
        {
            *to_m += piece.length_m;
            last.length_m += piece.length_m;
            return;
        }
        pieces.push(piece);
    };
    let mut joined: Vec<ClearancePiece<'a>> = Vec::with_capacity(pieces.len());
    for piece in pieces {
        keep(&mut joined, piece);
    }
    // a short rest before the first part joins it
    if joined.len() > 1
        && joined
            .first()
            .is_some_and(|piece| matches!(piece.cause, PieceCause::None))
        && joined
            .first()
            .is_some_and(|piece| piece.length_m <= crate::corridor_stage::EXCEPTION_REST_JOIN_M)
    {
        let rest = joined.remove(0);
        if let Some(first) = joined.first_mut()
            && let PieceCause::Part { from_m, .. } = &mut first.cause
        {
            *from_m -= rest.length_m;
            first.length_m += rest.length_m;
        }
    }
    // the place of a part is the middle of what it covers now
    for piece in &mut joined {
        if let PieceCause::Part { from_m, to_m, .. } = &piece.cause {
            piece.at = naves_core::rail::point_along(line, f64::midpoint(*from_m, *to_m));
        }
    }
    joined
}

/// The message of the `corridor_exception` of a run against a platform that is not placed (spec 5.5, plan Task 16): the
/// track is short of the room the platform of `own` needs beside itself, and the roads that had to give way there could
/// not be moved far enough.
fn platform_exception_message(run: &ClearanceRun, own: &str) -> String {
    format!(
        "railway stretch {} is {:.1} m from the edge of {} over {:.0} m, {:.1} m less than the {:.1} m clearance: a platform \
         stands beside railway stretch {own} there and is not placed, and the roads beside it could not be moved far \
         enough for the room it needs. move the road in the editor, or move the platform",
        run.stretch,
        run.distance_m,
        run.road,
        run.length_m,
        run.shortfall_m,
        naves_core::railclear::RAIL_ROAD_CLEARANCE_M
    )
}

/// What the message of an exception part adds where track stands on the road of it: the track on a road that the step holds
/// is no `rail_piece_on_road` of its own over the part (it has a cause), but the defect stays in the report and is said here,
/// once for each run of pieces that lies on the part (`from_m` to `to_m` along the stretch of `clearance`). An empty string
/// where none does.
fn track_on_road_note(
    clearance: &ClearanceRun,
    (from_m, to_m): (f64, f64),
    on_road: &[OnRoadRun],
    rails: &naves_core::roadnet::Rails,
) -> String {
    let Some(stretch) = rails.stretches.iter().find(|s| s.id == clearance.stretch) else {
        return String::new();
    };
    on_road
        .iter()
        .filter(|run| {
            run.stretch == clearance.stretch
                && crate::corridor_stage::way_of(&run.road_name)
                    == crate::corridor_stage::way_of(&clearance.road)
        })
        .filter_map(|run| {
            let start = naves_core::rail::along_line(&stretch.points, run.at);
            let (lo, hi) = (
                start.max(from_m.min(to_m)),
                (start + run.metres).min(from_m.max(to_m)),
            );
            (hi - lo > 1e-6).then_some((run, hi - lo))
        })
        .map(|(run, there)| {
            let count = run.last + 1 - run.first;
            if there + 0.5 >= run.metres {
                format!(
                    " The track stands on the road there: {count} piece(s) of track ({:.0} m) of railway stretch {} stand on road {}.",
                    run.metres, run.stretch, run.road_name
                )
            } else {
                format!(
                    " The track stands on the road there: {there:.0} m of the {count} piece(s) of track ({:.0} m) of railway stretch {} stand on road {}.",
                    run.metres, run.stretch, run.road_name
                )
            }
        })
        .collect::<Vec<String>>()
        .concat()
}

/// A run of pieces of track on a road as the build ends with it, whether the corridor step explains it or not: the figures the
/// rule `rail_piece_on_road` counts, and the ones it does not count for a run that has a cause (see [`RailReport::on_road`]).
#[derive(Debug, Clone, PartialEq)]
pub struct OnRoadSite {
    /// The railway stretch.
    pub stretch: String,
    /// The id of the road.
    pub road: String,
    /// Where the first piece of the run stands.
    pub at: (f64, f64),
    /// How many pieces the run has.
    pub pieces: usize,
    /// The length of the run's pieces, in metres.
    pub metres: f64,
    /// How many of the pieces are left out (no object, no bed) and not kept on the road.
    pub left_out: usize,
    /// The cause the corridor step names for it and what holds it, where it explains the run.
    pub cause: Option<(naves_core::corridor::Cause, String)>,
    /// Whether `corridor_exception` findings carry the whole run (their messages tell the track on the road). `false` where
    /// part of it, or all of it, is no exception's: then that part is a `rail_piece_on_road` finding of its own.
    pub carried: bool,
    /// The metres of the run that no `corridor_exception` finding carries: what the `rail_piece_on_road` finding is for.
    pub open_m: f64,
}

/// The [`OnRoadSite`]s of `runs`, each with the cause the corridor step names for it.
fn on_road_sites(
    runs: &[OnRoadRun],
    corridor: Option<&crate::corridor_stage::CorridorReport>,
    clearance: &[ClearanceRun],
    rails: &naves_core::roadnet::Rails,
) -> Vec<OnRoadSite> {
    runs.iter()
        .map(|run| {
            let (open_m, _) = open_m(run, corridor, clearance, rails);
            OnRoadSite {
                stretch: run.stretch.clone(),
                road: run.road_name.clone(),
                at: run.at,
                pieces: run.last + 1 - run.first,
                metres: run.metres,
                left_out: if run.left_out {
                    (run.last + 1 - run.first).saturating_sub(run.kept)
                } else {
                    0
                },
                cause: corridor
                    .and_then(|report| {
                        report.explains(&run.stretch, &run.road_name, run.at, run.metres)
                    })
                    .map(|exception| (exception.cause, exception.held_by.clone())),
                carried: open_m <= 0.0,
                open_m,
            }
        })
        .collect()
}

/// The `road_rail_conflict` of the part `length_m` of a clearance run that the corridor step cannot explain, at `at`
/// (spec 5.5): a defect, not a cause.
fn conflict_finding(run: &ClearanceRun, at: (f64, f64), length_m: f64) -> Violation {
    Violation {
        rule: Rule::RoadRailConflict,
        at,
        message: format!(
            "railway stretch {} is {:.1} m from the edge of road {} over {:.0} m, {:.1} m less than the {:.1} m clearance: the \
             room could not be made, the line there is held (by the other line, a bridge, a crossing or the map's edge) or the \
             fit cannot follow it",
            run.stretch,
            run.distance_m,
            run.road,
            length_m,
            run.shortfall_m,
            naves_core::railclear::RAIL_ROAD_CLEARANCE_M
        ),
    }
}

/// The `corridor_road_dropped` findings of the minor roads the corridor step cut out of a railway's bed or a water's
/// channel (spec 5.5): one for each, at the run it was cut out over.
fn dropped_findings(corridor: Option<&crate::corridor_stage::CorridorReport>) -> Vec<Violation> {
    let Some(report) = corridor else {
        return Vec::new();
    };
    report
        .dropped
        .iter()
        .map(|cut| {
            let water = report
                .ids
                .iter()
                .any(|(kind, id)| *kind == naves_core::corridor::Kind::Water && *id == cut.beside);
            let (bed, room) = if water {
                (
                    format!("channel of the waterway {}", cut.beside),
                    "their room from the channel".to_owned(),
                )
            } else {
                (
                    format!("bed of railway stretch {}", cut.beside),
                    format!(
                        "the {:.1} m clearance from the track",
                        naves_core::railclear::RAIL_ROAD_CLEARANCE_M
                    ),
                )
            };
            Violation {
                rule: Rule::CorridorRoadDropped,
                at: run_place(report, &cut.id).unwrap_or_default(),
                message: format!(
                    "road stretch {} lay with its surface in the {bed} over {:.0} m ({:.0} m to {:.0} m of its line): a \
                     minor road there is cut out, and its two parts end where their end caps keep {room}",
                    cut.id, cut.length_m, cut.from, cut.to,
                ),
            }
        })
        .collect()
}

/// The `corridor_in_water` findings of the members the corridor step moved that still stand in a water area drawn as an area
/// (or, for water, run into another water, off the map or across themselves) after it held that part: one for each, at a
/// point there.
fn in_water_findings(corridor: Option<&crate::corridor_stage::CorridorReport>) -> Vec<Violation> {
    let Some(report) = corridor else {
        return Vec::new();
    };
    report
        .in_water
        .iter()
        .map(|(id, at, cause)| {
            let what = match cause {
                Cause::OtherWater => "runs into another river or stream",
                Cause::OffMap => "leaves the map",
                Cause::SelfCrossing => "crosses itself",
                _ => "stands in a water area drawn as an area",
            };
            Violation {
                rule: Rule::CorridorInWater,
                at: *at,
                message: format!(
                    "{id} still {what} after the corridor step held the part of it that would: the room it was moved for could \
                     not be made without that"
                ),
            }
        })
        .collect()
}

/// The `road_water_conflict` and `rail_water_conflict` findings of the runs of a road or a railway against water that the
/// corridor step cannot explain (with the water stage on): a defect, not a cause.
fn water_conflict_findings(
    corridor: Option<&crate::corridor_stage::CorridorReport>,
) -> Vec<Violation> {
    use naves_core::corridor::Kind;
    let Some(report) = corridor else {
        return Vec::new();
    };
    report
        .unexplained_water
        .iter()
        .filter_map(|run| {
            let (a, b) = (report.ids.get(run.a)?, report.ids.get(run.b)?);
            let (line, water) = match (a.0, b.0) {
                (Kind::Road | Kind::Rail, Kind::Water) => (a, b),
                (Kind::Water, Kind::Road | Kind::Rail) => (b, a),
                _ => return None,
            };
            let (rule, what) = if line.0 == Kind::Rail {
                (Rule::RailWaterConflict, "railway stretch")
            } else {
                (Rule::RoadWaterConflict, "road")
            };
            Some(Violation {
                rule,
                at: run.at,
                message: format!(
                    "{what} {} is {:.1} m short of its room to the channel of {} over {:.0} m: the corridor step has no \
                     cause for it (move one of the two lines in the editor)",
                    line.1, run.short_m, water.1, run.length_m
                ),
            })
        })
        .collect()
}

/// The `corridor_knot` findings of the members the corridor step moved whose line it could not keep from tying into a knot
/// after it held the part around it: one for each, at the knot, with how far the line turns there.
fn knot_findings(corridor: Option<&crate::corridor_stage::CorridorReport>) -> Vec<Violation> {
    let Some(report) = corridor else {
        return Vec::new();
    };
    report
        .knots
        .iter()
        .map(|(id, knot)| Violation {
            rule: Rule::CorridorKnot,
            at: knot.at,
            message: format!(
                "{id} turns {:.0} degrees within 8 m where the corridor step moved it, a knot its drawn line does not have: no \
                 piece follows it, so the road may be placed off its line there",
                knot.turn_deg
            ),
        })
        .collect()
}

/// Where the runs of the member `id` were, before the step moved anything: the place of the first run of `report` that
/// names it.
fn run_place(report: &crate::corridor_stage::CorridorReport, id: &str) -> Option<(f64, f64)> {
    report.place_of(id)
}

/// How far the built line of a moved reach lies from the drawn one at least before a cut there is the move's, in metres.
const CHANNEL_MOVED_M: f64 = 1.0;

/// The step along a moved reach at which its cut is read, in metres.
const CHANNEL_STEP_M: f64 = 2.0;

/// The `corridor_earthwork_large` findings of the reaches the corridor step moved (`moved`) whose channel is cut more than
/// [`naves_core::corridor::EARTHWORK_REPORT_M`] under the original ground where it was moved (spec 6, plan Task 19): one
/// for each, at the deepest place among those where the built line lies at least [`CHANNEL_MOVED_M`] from the drawn one. A
/// deep cut where the water stayed is the work of its levels, not of the move. `cut_at` is how far the ground at a place
/// lies under the original ground, in metres.
fn moved_channel_findings(
    moved: &[MovedReach],
    cut_at: &dyn Fn((f64, f64)) -> f64,
) -> Vec<Violation> {
    moved
        .iter()
        .filter_map(|reach| {
            let mut worst: Option<(f64, (f64, f64), f64)> = None;
            for at in points_along(&reach.to, CHANNEL_STEP_M) {
                let Some(aside) = reach
                    .from
                    .windows(2)
                    .filter_map(|pair| match pair {
                        &[a, b] => Some(distance_to_segment(at, a, b)),
                        _ => None,
                    })
                    .min_by(f64::total_cmp)
                else {
                    continue;
                };
                let depth = cut_at(at);
                if aside >= CHANNEL_MOVED_M && worst.is_none_or(|(deepest, _, _)| depth > deepest) {
                    worst = Some((depth, at, aside));
                }
            }
            let (depth, at, aside) =
                worst.filter(|w| w.0 > naves_core::corridor::EARTHWORK_REPORT_M)?;
            Some(Violation {
                rule: Rule::CorridorEarthworkLarge,
                at,
                message: format!(
                    "the water {} was moved {aside:.1} m aside here to make room, and its channel is cut {depth:.1} m under \
                     the original ground: more than the {:.1} m earthwork may take",
                    reach.id,
                    naves_core::corridor::EARTHWORK_REPORT_M
                ),
            })
        })
        .collect()
}

/// The `corridor_earthwork_large` findings of the road stretches the corridor step moved whose placed profile lies more
/// than [`naves_core::corridor::EARTHWORK_REPORT_M`] from the original ground (spec 5.5): one for each, at its worst piece.
fn earthwork_findings(
    corridor: Option<&crate::corridor_stage::CorridorReport>,
    pieces: &[PieceCheck],
    roads: &[naves_core::roadplace::PlacedRoad],
) -> Vec<Violation> {
    let Some(report) = corridor else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for moved in report
        .moved
        .iter()
        .filter(|moved| moved.kind == naves_core::corridor::Kind::Road)
    {
        let worst = pieces
            .iter()
            .filter(|piece| {
                roads
                    .get(piece.slot)
                    .is_some_and(|road| road.slot.stretch == moved.id)
            })
            .filter(|piece| piece.off_ground_m.abs() > naves_core::corridor::EARTHWORK_REPORT_M)
            .max_by(|a, b| a.off_ground_m.abs().total_cmp(&b.off_ground_m.abs()));
        let Some(piece) = worst else {
            continue;
        };
        out.push(Violation {
            rule: Rule::CorridorEarthworkLarge,
            at: piece.start,
            message: format!(
                "road stretch {} was moved {:.1} m aside to make room, and its surface there is {:.1} m {} the original \
                 ground: the ground is shaped that deep for it, which is more than the {:.1} m a road may be carried",
                moved.id,
                moved.sideways_m,
                piece.off_ground_m.abs(),
                if piece.off_ground_m < 0.0 {
                    "below"
                } else {
                    "above"
                },
                naves_core::corridor::EARTHWORK_REPORT_M
            ),
        });
    }
    out.sort_by(|a, b| a.at.partial_cmp(&b.at).unwrap_or(std::cmp::Ordering::Equal));
    out
}

/// The slot of the first object of the crossings of a rail stretch: the pieces of the track use the slots below it (the
/// slot of a crossing object is `CROSSING_SLOT_BASE + 8 * crossing + part`, the crossing counted along the stretch).
pub const CROSSING_SLOT_BASE: u32 = 1_000_000;

/// How far beyond the road's edge the barriers stand, in metres.
const BARRIER_BESIDE_M: f64 = 1.0;

/// A level crossing found by the classification, whose heights are checked once they are solved.
#[derive(Debug, Clone, PartialEq)]
struct CrossingCandidate {
    /// The id of the road stretch.
    road: String,
    /// Whether a junction piece covers the crossing (no block).
    junction: bool,
    site: CrossingSite,
}

impl CrossingCandidate {
    /// How far above the rail's profile the road's surface is held at the crossing, in metres: the top of the crossing block
    /// ([`naves_core::rail::crossing_rise_m`]), or the rail heads where a junction piece covers it and no block lies (R58).
    fn rise(&self) -> f64 {
        if self.junction {
            naves_core::rail::rail_head_above_profile_m(self.site.small)
        } else {
            naves_core::rail::crossing_rise_m(self.site.small)
        }
    }
}

/// A level crossing of a road and a rail, as the objects are made from it.
#[derive(Debug, Clone, PartialEq)]
pub struct CrossingSite {
    /// The id of the rail stretch.
    pub rail: String,
    /// Whether the rail is of the small set (a narrow-gauge line gets the small crossing block).
    pub small: bool,
    /// Where the lines cross, in map metres.
    pub at: (f64, f64),
    /// The heading of the rail there ([`naves_core::rail::line_heading_at`]).
    pub rail_heading: f64,
    /// The heading of the road there.
    pub road_heading: f64,
    /// The width of the road in metres.
    pub road_width: f64,
    /// Whether barriers stand beside the track (see [`naves_core::rail::has_barriers`]).
    pub barrier: bool,
}

/// The bed of one railway stretch: the line and how wide the terrain is held level across it (design 5.2).
#[derive(Debug, Clone, PartialEq)]
pub struct RailBed {
    /// The stretch's id.
    pub stretch: String,
    /// The OpenStreetMap line of the stretch in map metres.
    pub points: Vec<(f64, f64)>,
    /// The width of the bed in metres, not scaled: [`RAIL_BED_SINGLE_M`], or [`RAIL_BED_DOUBLE_M`] for two tracks or more.
    pub width_m: f64,
    /// Whether the terrain is shaped to it: not under a bridge.
    pub shaped: bool,
    /// Whether the line is an abandoned railway (a trackbed only): it carries no track and no objects.
    pub trackbed: bool,
}

/// How much steeper than the limit a solved piece may read before `rail_grade` is told, as rise over run (the solve keeps its rows
/// within a few tenths of a per cent).
const RAIL_GRADE_READ_TOLERANCE: f64 = 0.005;

impl RailTrack {
    /// Sets the solved `strips` and the levels of the pieces from them.
    fn solved(&mut self, mut strips: Vec<RoadStrip>) {
        let flat: Vec<PlacedRoad> = self.chains.iter().flatten().cloned().collect();
        branch_starts_on_turnouts(&mut strips, &flat, &self.branch_ties);
        starts_on_bridge_ends(&mut strips);
        self.levels = rail_levels(&flat, &strips)
            .into_iter()
            .zip(&flat)
            .filter_map(|(level, piece)| {
                Some((
                    ObjectId {
                        feature: piece.slot.stretch.clone(),
                        preset: "rail".to_string(),
                        slot: piece.slot.index,
                    },
                    level?,
                ))
            })
            .collect();
        self.strips = strips;
        self.refresh_crossings();
    }

    /// Keeps the pieces left out on a road (R63, R65) whose solved track stands more than [`ON_ROAD_PROFILE_APART_M`] above or
    /// below the solved road (`net` and its `strips`) at the piece's start, origin or end: the track runs beside the road on a
    /// bank or in a cut there, not on its surface. Their objects are made after all and their bed is shaped again. Call it on the
    /// solved track ([`RailTrack::solved`]), before the beds are read.
    fn keep_pieces_off_the_road_profile(&mut self, net: &PlacedNetwork, strips: &[RoadStrip]) {
        let stretches = self.piece_stretches();
        let road_of = |slot: usize| net.roads.get(slot).map(|r| r.slot.stretch.as_str());
        let rail_of = |slot: usize| stretches.get(slot).map(String::as_str);
        let back: Vec<(String, u32)> = self
            .left_out
            .iter()
            .filter(|((stretch, _), piece)| {
                piece.samples.iter().any(|&at| {
                    match (
                        height_on(strips, &road_of, &piece.road, at),
                        height_on(&self.strips, &rail_of, stretch, at),
                    ) {
                        (Some(road), Some(rail)) => (rail - road).abs() > ON_ROAD_PROFILE_APART_M,
                        _ => false,
                    }
                })
            })
            .map(|(key, _)| key.clone())
            .collect();
        for key in back {
            let Some(piece) = self.left_out.remove(&key) else {
                continue;
            };
            self.on_road.remove(&key);
            let (stretch, slot) = key;
            if let Some(run) = self.on_road_runs.iter_mut().find(|r| {
                r.stretch == stretch
                    && usize::try_from(slot).is_ok_and(|k| (r.first..=r.last).contains(&k))
            }) {
                run.kept += 1;
            }
            if piece.turned {
                self.turned.insert(piece.object.id.clone());
            }
            // in the order of the stretches and their slots: after the last piece of the stretch before it
            let at = self
                .objects
                .iter()
                .position(|o| o.id.feature == stretch && o.id.slot > slot)
                .or_else(|| {
                    self.objects
                        .iter()
                        .rposition(|o| o.id.feature == stretch)
                        .map(|k| k + 1)
                })
                .unwrap_or(self.objects.len());
            self.objects.insert(at, piece.object);
            self.piece_count += 1;
        }
    }

    /// The `rail_piece_on_road` findings of the runs of pieces on a road, as they are after
    /// [`RailTrack::keep_pieces_off_the_road_profile`]; the runs the corridor step explains are none of them, they are a
    /// `corridor_exception` (spec 5.5, plan Task 15).
    fn on_road_findings(
        &self,
        corridor: Option<&crate::corridor_stage::CorridorReport>,
    ) -> Vec<Violation> {
        on_road_findings(&self.on_road_runs, corridor, &self.clearance, &self.rails)
    }

    /// The `rail_grade` findings of the solved pieces: a piece whose own grade (the height at its end less the one at its start,
    /// over its run, the part of a bridge model beyond its line included) is steeper than `max_grade` by more than half a per
    /// cent. This reads what the solve left, not what it gave way on, so it holds for the joint and the grid solve alike.
    /// `told` are the places of the `rail_grade` findings the solve made already (the grid solve's, one per square of
    /// [`naves_core::gridsolve::FINDING_SQUARE_M`] metres): a piece whose origin lies in the square of one of them is not told again.
    fn check_grades(&mut self, max_grade: f64, told: &[(f64, f64)]) {
        let square = |p: (f64, f64)| {
            (
                (p.0 / naves_core::gridsolve::FINDING_SQUARE_M).floor(),
                (p.1 / naves_core::gridsolve::FINDING_SQUARE_M).floor(),
            )
        };
        let told: Vec<(f64, f64)> = told.iter().copied().map(square).collect();
        let mut found = Vec::new();
        for piece in self.chains.iter().flatten() {
            if piece.model.is_empty() {
                continue;
            }
            let here = square((piece.origin.x, piece.origin.y));
            if told
                .iter()
                .any(|t| (t.0 - here.0).abs() < 0.5 && (t.1 - here.1).abs() < 0.5)
            {
                continue;
            }
            let id = ObjectId {
                feature: piece.slot.stretch.clone(),
                preset: "rail".to_string(),
                slot: piece.slot.index,
            };
            let Some(level) = self.levels.get(&id).filter(|l| l.grade.is_finite()) else {
                continue;
            };
            if level.grade.abs() > max_grade + RAIL_GRADE_READ_TOLERANCE {
                found.push(Violation {
                    rule: Rule::RailGrade,
                    at: (piece.origin.x, piece.origin.y),
                    message: format!(
                        "railway piece {}/{} has a grade of {:.1} %, steeper than the {:.1} % of the railway",
                        piece.slot.stretch,
                        piece.slot.index,
                        level.grade.abs() * 100.0,
                        max_grade * 100.0
                    ),
                });
            }
        }
        self.violations.extend(found);
    }

    /// Takes the railway points of `nodes` on the rail stretches of `joined` (the graph with the rails) and the platform
    /// ways `platforms` for the objects of signals, buffer stops and platforms ([`naves_core::rail::point_objects`]); the
    /// objects are made by [`RailTrack::refresh_points`] on the solved heights. A platform on a bridge is left out.
    fn set_points(
        &mut self,
        joined: &RoadGraph,
        nodes: &[naves_core::railgraph::RailNode],
        platforms: &[Vec<(f64, f64)>],
        features: &[Feature],
    ) {
        use naves_core::railgraph::RailPointKind;
        let widths: BTreeMap<&str, f64> = self
            .beds
            .iter()
            .map(|b| (b.stretch.as_str(), b.width_m))
            .collect();
        // an abandoned line is only shaped and painted: it carries no signals, buffer stops or platforms
        let trackbeds: BTreeSet<&str> = self
            .beds
            .iter()
            .filter(|b| b.trackbed)
            .map(|b| b.stretch.as_str())
            .collect();
        self.point_lines = joined
            .stretches
            .iter()
            .map(|s| naves_core::rail::RailLine {
                reversed: runs_against_its_way(s, features),
                // the set the track was placed with, not the family of the stretch: a standard spur on the small set
                small: self
                    .sets
                    .get(&s.id)
                    .copied()
                    .unwrap_or(s.family == naves_core::catalog::Family::RailSmall),
                rail: s.family.line_kind() == naves_core::catalog::LineKind::Rail
                    && !s.tunnel
                    && !trackbeds.contains(s.id.as_str()),
                bridge: s.bridge,
                id: s.id.clone(),
                points: s.points.clone(),
                bed_m: widths
                    .get(s.id.as_str())
                    .copied()
                    .unwrap_or(naves_core::rail::RAIL_BED_SINGLE_M),
            })
            .collect();
        // a line moved off its line of OpenStreetMap (away from a road, widened in a curve) finds its points by that line; a point
        // too far from the moved line is told
        let (found, lost) = naves_core::railgraph::rail_points_moved_with_lost(
            joined,
            nodes,
            &self.rails.osm_lines,
        );
        self.points = found
            .into_iter()
            .filter(|p| match p.kind {
                RailPointKind::Signal | RailPointKind::BufferStop => true,
                RailPointKind::Station | RailPointKind::Halt | RailPointKind::Stop => {
                    !joined.stretches.get(p.stretch).is_some_and(|s| s.bridge)
                }
                _ => false,
            })
            .collect();
        self.point_violations = lost_point_findings(&lost);
        self.place_buffer_stops();
        self.platforms = platforms.to_vec();
    }

    /// Moves the buffer stops off the pieces left out on a road and off the roads, and tells it (`rail_piece_on_road`).
    fn place_buffer_stops(&mut self) {
        // a buffer stop stands at the end of the last piece of track that is made, where pieces at the end of its line are left
        // out on a road (R65)
        let mut pieces: BTreeMap<String, Vec<naves_core::rail::TrackPiece>> = BTreeMap::new();
        for piece in self.chains.iter().flatten() {
            let out = self
                .on_road
                .contains(&(piece.slot.stretch.clone(), piece.slot.index));
            pieces.entry(piece.slot.stretch.clone()).or_default().push((
                (piece.start.x, piece.start.y),
                (piece.end.x, piece.end.y),
                out,
            ));
        }
        let moved = naves_core::rail::buffer_stops_at_kept_track(
            &self.point_lines,
            &mut self.points,
            &pieces,
        );
        self.point_violations
            .extend(moved.iter().map(|stop| Violation {
                rule: Rule::RailPieceOnRoad,
                at: stop.at,
                message: match stop.by_m {
                    Some(by) => format!(
                        "buffer stop at node {} of railway stretch {}: the track at its end is left out on a road, the stop \
                         stands at the end of the last piece made ({by:.1} m back along the track)",
                        stop.node, stop.stretch
                    ),
                    None => format!(
                        "buffer stop at node {} of railway stretch {}: no piece of its track is made, it is left out",
                        stop.node, stop.stretch
                    ),
                },
            }));
        // a buffer stop never stands on a road: it is pulled back along its track off it, and told (R64)
        let pulled = naves_core::rail::buffer_stops_off_roads(
            &self.point_lines,
            &mut self.points,
            &self.neighbours,
        );
        self.point_violations
            .extend(pulled.iter().map(|stop| Violation {
                rule: Rule::RailPieceOnRoad,
                at: stop.at,
                message: match stop.by_m {
                    Some(by) => format!(
                        "buffer stop at node {} of railway stretch {} would stand on a road: pulled back {by:.1} m along the track",
                        stop.node, stop.stretch
                    ),
                    None => format!(
                        "buffer stop at node {} of railway stretch {} would stand on a road and cannot be pulled back off it: it is \
                         left out",
                        stop.node, stop.stretch
                    ),
                },
            }));
    }

    /// Makes the objects of the railway points again on the solved strips ([`naves_core::rail::point_objects`]), with
    /// the slots from [`naves_core::rail::POINT_SLOT_BASE`], and gives each the height of its track in [`RailTrack::levels`].
    fn refresh_points(&mut self) {
        use naves_core::rail::POINT_SLOT_BASE;
        let is_point = |id: &ObjectId| id.preset == "rail" && id.slot >= POINT_SLOT_BASE;
        self.objects.retain(|o| !is_point(&o.id));
        self.levels.retain(|id, _| !is_point(id));
        let stretches = self.piece_stretches();
        // a platform with no room beside its track (a road, the bed of another track) is not made, as a whole (R43): it would stand
        // on it. A track that shares a node with the own track (its continuation, a loop, a branch) only has to keep the platform's
        // own offset (R54)
        let trackbeds: BTreeSet<&str> = self
            .beds
            .iter()
            .filter(|b| b.trackbed)
            .map(|b| b.stretch.as_str())
            .collect();
        let room = |stretch: &str, centres: &[(f64, f64)]| {
            let own: Vec<i64> = self
                .rails
                .stretches
                .iter()
                .filter(|s| s.id == stretch)
                .flat_map(|s| [s.start, s.end])
                .collect();
            let own_line: &[(f64, f64)] = self
                .rails
                .stretches
                .iter()
                .find(|s| s.id == stretch)
                .map_or(&[], |s| s.points.as_slice());
            let (joined, tracks): (Vec<_>, Vec<_>) = self
                .rails
                .stretches
                .iter()
                .filter(|s| {
                    s.id != stretch
                        && !s.tunnel
                        && !s.bridge
                        && naves_core::catalog::Family::RAILS.contains(&s.family)
                        && !trackbeds.contains(s.id.as_str())
                })
                .partition(|s| own.contains(&s.start) || own.contains(&s.end));
            let joined: Vec<&[(f64, f64)]> = joined.iter().map(|s| s.points.as_slice()).collect();
            let tracks: Vec<&[(f64, f64)]> = tracks.iter().map(|s| s.points.as_slice()).collect();
            centres
                .iter()
                .filter_map(|c| {
                    naves_core::railclear::platform_shortfall_joined(
                        *c,
                        &self.neighbours,
                        &tracks,
                        own_line,
                        &joined,
                    )
                })
                .max_by(f64::total_cmp)
        };
        let made = naves_core::rail::point_objects_with(
            &self.point_lines,
            &self.points,
            &self.platforms,
            &|id, at| {
                height_on(
                    &self.strips,
                    &|slot| stretches.get(slot).map(String::as_str),
                    id,
                    at,
                )
            },
            &room,
        );
        self.platform_violations = made
            .dropped
            .iter()
            .map(|d| Violation {
                rule: Rule::RoadRailConflict,
                at: d.at,
                message: format!(
                    "platform at railway stretch {}: no room beside the track, {:.1} m short of the clearance from a road or another \
                     track (the roads beside it could not be moved far enough): the platform is not placed here",
                    d.stretch, d.shortfall_m
                ),
            })
            .collect();
        self.platform_dropped = made.dropped.iter().map(|d| d.stretch.clone()).collect();
        let made = made.objects;
        self.platforms_made = made.iter().filter(|m| m.platform).count();
        for m in made {
            self.levels.insert(
                m.object.id.clone(),
                RailLevel {
                    height: m.height,
                    grade: 0.0,
                },
            );
            self.objects.push(m.object);
        }
    }

    /// Takes the level crossings of `crossings` (found in `joined`, the graph with the rails) as the sites of the crossing
    /// objects, keeps the grade-separated ones, and makes the objects ([`RailTrack::refresh_crossings`]).
    fn set_crossings(
        &mut self,
        joined: &RoadGraph,
        crossings: &[RailCrossing],
        catalog: &PieceCatalog,
        roads: Option<(&PlacedNetwork, &[RoadStrip])>,
    ) {
        self.candidates = crossings
            .iter()
            .filter_map(|c| {
                let RailCrossing::Level {
                    road,
                    rail,
                    at,
                    barrier,
                    junction,
                } = *c
                else {
                    return None;
                };
                let (road, rail) = (joined.stretches.get(road)?, joined.stretches.get(rail)?);
                // an abandoned line has no track: the road crosses a gravel path, there is no block and no barrier (R41)
                if self.beds.iter().any(|b| b.trackbed && b.stretch == rail.id) {
                    return None;
                }
                Some(CrossingCandidate {
                    road: road.id.clone(),
                    junction,
                    site: CrossingSite {
                        rail: rail.id.clone(),
                        small: rail.family == naves_core::catalog::Family::RailSmall,
                        at,
                        rail_heading: naves_core::rail::line_heading_at(&rail.points, at),
                        road_heading: naves_core::rail::line_heading_at(&road.points, at),
                        road_width: catalog
                            .pieces(road.family)
                            .first()
                            .map_or_else(|| road.family.width_m(), |p| p.width),
                        barrier,
                    },
                })
            })
            .collect();
        self.separations = crossings
            .iter()
            .filter(|c| !matches!(c, RailCrossing::Level { .. }))
            .copied()
            .collect();
        self.check_ties(roads);
    }

    /// Reads the heights of the road and of the rail at every level crossing ([`RailTrack::set_crossings`]) on the solved
    /// `roads` (the network and its strips) and the track's own strips: a crossing whose two lines stand more than
    /// [`naves_core::rail::LEVEL_STEP_TOLERANCE_M`] apart is reported as `rail_level_crossing_step` (also inside a
    /// junction piece, where no block would lie anyway) and gets no block; a crossing inside a junction piece gets none
    /// either. Called again when the heights change (the grid solve), it replaces the findings and the sites made before.
    fn check_ties(&mut self, roads: Option<(&PlacedNetwork, &[RoadStrip])>) {
        let stretches = self.piece_stretches();
        let mut steps = Vec::new();
        let mut sites = Vec::new();
        let mut junction_sites = Vec::new();
        for candidate in &self.candidates {
            let site = &candidate.site;
            let at = site.at;
            // the road is held at the top of the block, above the rail's profile; inside a junction piece (no block) at the rail
            // heads
            let rise = candidate.rise();
            if let Some((net, strips)) = roads
                && let (Some(on_road), Some(on_rail)) = (
                    height_on(
                        strips,
                        &|slot| net.roads.get(slot).map(|r| r.slot.stretch.as_str()),
                        &candidate.road,
                        at,
                    ),
                    height_on(
                        &self.strips,
                        &|slot| stretches.get(slot).map(String::as_str),
                        &site.rail,
                        at,
                    ),
                )
                && (on_road - on_rail - rise).abs() > naves_core::rail::LEVEL_STEP_TOLERANCE_M
            {
                steps.push(Violation {
                    rule: Rule::RailLevelCrossingStep,
                    at,
                    message: format!(
                        "road {} and railway {} cross level but stand {:.2} m apart (road {:.2} m, rail {:.2} m): \
                         the solve could not keep them at one height, so no crossing block is laid",
                        candidate.road,
                        site.rail,
                        (on_road - on_rail - rise).abs(),
                        on_road,
                        on_rail
                    ),
                });
                continue;
            }
            // a junction piece covers the crossing: no block
            if candidate.junction {
                junction_sites.push(site.clone());
            } else {
                sites.push(site.clone());
            }
        }
        self.sites = sites;
        self.junction_sites = junction_sites;
        self.violations
            .retain(|v| v.rule != Rule::RailLevelCrossingStep);
        self.violations.extend(steps);
        self.refresh_crossings();
    }

    /// Makes the objects of the sites again on the solved strips: a crossing block laid on the track along the rail at the
    /// height of the rail's profile, and where the road has barriers one on each side of the track facing the road. The
    /// ids are `rail/<stretch>/<slot>` with the slots from [`CROSSING_SLOT_BASE`] up to [`naves_core::rail::POINT_SLOT_BASE`], the crossings of a stretch counted
    /// along it, so they stay the same however the track is made. With no solved strip a site has no object.
    fn refresh_crossings(&mut self) {
        let is_crossing = |id: &ObjectId| {
            id.preset == "rail"
                && (CROSSING_SLOT_BASE..naves_core::rail::POINT_SLOT_BASE).contains(&id.slot)
        };
        self.objects.retain(|o| !is_crossing(&o.id));
        self.levels.retain(|id, _| !is_crossing(id));
        let mut order: Vec<&CrossingSite> = self.sites.iter().collect();
        order.sort_by(|a, b| {
            a.rail
                .cmp(&b.rail)
                .then(a.at.0.total_cmp(&b.at.0))
                .then(a.at.1.total_cmp(&b.at.1))
        });
        let mut counted: BTreeMap<String, u32> = BTreeMap::new();
        let mut added = Vec::new();
        let stretches = self.piece_stretches();
        for site in order {
            // the height of the site's own rail
            let Some(height) = height_on(
                &self.strips,
                &|slot| stretches.get(slot).map(String::as_str),
                &site.rail,
                site.at,
            ) else {
                continue;
            };
            let n = counted.entry(site.rail.clone()).or_insert(0);
            let first = CROSSING_SLOT_BASE.saturating_add(n.saturating_mul(8));
            *n += 1;
            let make = |part: u32, model: &str, at: (f64, f64), yaw: f64| {
                let id = ObjectId {
                    feature: site.rail.clone(),
                    preset: "rail".to_string(),
                    slot: first.saturating_add(part),
                };
                (
                    GeneratedObject {
                        id: id.clone(),
                        model: model.to_string(),
                        x: at.0,
                        y: at.1,
                        yaw,
                        scale: 1.0,
                    },
                    id,
                )
            };
            let family = if site.small {
                naves_core::catalog::Family::RailSmall
            } else {
                naves_core::catalog::Family::Rail
            };
            // the block covers the road's width measured along the track
            let covered = site.road_width / crossing_sine(site).max(MIN_CROSSING_SINE);
            added.push(make(
                0,
                naves_core::rail::crossing_block_model(family, covered),
                site.at,
                site.rail_heading,
            ));
            if site.barrier {
                for (part, (at, yaw)) in barrier_spots(site).into_iter().enumerate() {
                    let part = u32::try_from(part).unwrap_or(0).saturating_add(1);
                    added.push(make(part, naves_core::rail::CROSSING_BARRIER, at, yaw));
                }
            }
            for (_, id) in added.iter().rev().take(if site.barrier { 3 } else { 1 }) {
                self.levels
                    .insert(id.clone(), RailLevel { height, grade: 0.0 });
            }
        }
        self.objects
            .extend(added.into_iter().map(|(object, _)| object));
        self.refresh_points();
    }

    /// The ties the grid solve holds: the branches of the turnouts and every level crossing that has a block. The grid has one
    /// ground, so the road and the rail meet at one height there; the road gets the hump of the block after the solve
    /// ([`RailTrack::crossing_humps`]), the track is never bent for it.
    #[must_use]
    pub fn grid_ties(&self) -> Vec<LevelTie> {
        let mut ties = self.branch_ties.clone();
        ties.extend(self.candidates.iter().map(|c| LevelTie {
            at: c.site.at,
            road: c.road.clone(),
            rail: c.site.rail.clone(),
            rise: 0.0,
        }));
        ties
    }

    /// How far the object `id` stands below the height of its level, in metres: [`naves_core::rail::RAIL_SINK_M`] for the
    /// track and what stands on it (platforms, signals, barriers, line breaks), [`naves_core::rail::RAIL_SINK_SMALL_M`] on a line of
    /// the small set, none for a bridge (its deck is not sunk).
    #[must_use]
    pub fn sink_of(&self, id: &ObjectId) -> f64 {
        if self.deck_offsets.contains_key(id) {
            return 0.0;
        }
        if self.sets.get(&id.feature).copied().unwrap_or(false) {
            naves_core::rail::RAIL_SINK_SMALL_M
        } else {
            naves_core::rail::RAIL_SINK_M
        }
    }

    /// [`RailTrack::piece_stretches`] with an empty name for each piece left out on a road (R64): its bed is not shaped.
    fn bed_stretches(&self) -> Vec<String> {
        self.chains
            .iter()
            .flatten()
            .map(|piece| {
                if self
                    .on_road
                    .contains(&(piece.slot.stretch.clone(), piece.slot.index))
                {
                    String::new()
                } else {
                    piece.slot.stretch.clone()
                }
            })
            .collect()
    }

    /// The stretch of every piece of the chains, flat, in the order the slots of the strips index them.
    #[must_use]
    pub fn piece_stretches(&self) -> Vec<String> {
        self.chains
            .iter()
            .flatten()
            .map(|piece| piece.slot.stretch.clone())
            .collect()
    }

    /// The ids of the stretches that are an abandoned line (a trackbed): a path on the old line.
    #[must_use]
    pub fn path_stretches(&self) -> BTreeSet<&str> {
        self.beds
            .iter()
            .filter(|b| b.trackbed)
            .map(|b| b.stretch.as_str())
            .collect()
    }

    /// The chains of the track with the width of each piece set to the bed of its stretch; a piece left out on a road (R63,
    /// R65) has width 0: no bed is shaped under it.
    #[must_use]
    pub fn sized_chains(&self) -> Vec<Vec<PlacedRoad>> {
        let widths: BTreeMap<&str, f64> = self
            .beds
            .iter()
            .map(|b| (b.stretch.as_str(), b.width_m))
            .collect();
        self.chains
            .iter()
            .map(|chain| {
                chain
                    .iter()
                    .map(|piece| PlacedRoad {
                        width: if self
                            .on_road
                            .contains(&(piece.slot.stretch.clone(), piece.slot.index))
                        {
                            0.0
                        } else {
                            widths
                                .get(piece.slot.stretch.as_str())
                                .copied()
                                .unwrap_or(piece.width)
                        },
                        ..piece.clone()
                    })
                    .collect()
            })
            .collect()
    }

    /// The strips of the track cut into runs of one bed width ([`naves_core::railbed::bed_strips`]), the widths of
    /// [`RailTrack::beds`]; with `shaped_only` a stretch that is not shaped (under a bridge) is left out.
    #[must_use]
    pub fn bed_strips(&self, strips: &[RoadStrip], shaped_only: bool) -> Vec<RoadStrip> {
        let beds = self.bed_strips_unraised(strips, shaped_only);
        // the ground under a crossing block reaches the road's surface (the block stands above the rail's profile), and inside a
        // junction piece the road at the rail heads
        let sites: Vec<(&CrossingSite, f64)> = self
            .sites
            .iter()
            .map(|site| (site, naves_core::rail::crossing_rise_m(site.small)))
            .chain(self.junction_sites.iter().map(|site| {
                (
                    site,
                    naves_core::rail::rail_head_above_profile_m(site.small),
                )
            }))
            .collect();
        let (raises, on) = self.bed_raises(&sites);
        naves_core::railbed::raise_at_crossings(&beds, &raises, &on)
    }

    /// The ground between the beds of the track and the roads beside it, as strips the terrain is shaped to
    /// ([`naves_core::railclear::earthwork_between`], ruling R52): one slope from the rail's solved height to the road's (`strips`,
    /// the roads' solved strips) from the bed's edge to the road's edge. Abandoned lines and stretches whose bed is not shaped (a
    /// bridge) get none.
    #[must_use]
    pub fn earthwork_between(&self, strips: &[RoadStrip]) -> Vec<RoadStrip> {
        if self.neighbours.is_empty() {
            return Vec::new();
        }
        let stretches = self.bed_stretches();
        let road_height = |i: usize, q: (f64, f64)| -> Option<f64> {
            let reach = self.neighbours.get(i)?.half_width + 1.0;
            let mut best: Option<(f64, f64)> = None;
            for strip in strips {
                for pair in strip.joints.windows(2) {
                    let [a, b] = pair else { continue };
                    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                    let len2 = dx * dx + dy * dy;
                    let t = if len2 > 0.0 {
                        (((q.0 - a.0) * dx + (q.1 - a.1) * dy) / len2).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let gap = (q.0 - a.0 - t * dx).hypot(q.1 - a.1 - t * dy);
                    if gap <= reach && best.is_none_or(|(g, _)| gap < g) {
                        best = Some((gap, a.2 + t * (b.2 - a.2)));
                    }
                }
            }
            best.map(|(_, h)| h)
        };
        let mut out = Vec::new();
        for bed in self.beds.iter().filter(|b| b.shaped && !b.trackbed) {
            for strip in &self.strips {
                // the runs of the strip's segments that are this stretch's, as profiles
                let mut profile: Vec<(f64, f64, f64)> = Vec::new();
                for (k, pair) in strip.joints.windows(2).enumerate() {
                    let [a, b] = pair else { continue };
                    let on = strip
                        .slots
                        .get(k)
                        .and_then(|slot| stretches.get(*slot))
                        .is_some_and(|s| *s == bed.stretch)
                        && !strip.bridge.get(k).copied().unwrap_or(false);
                    if on {
                        if profile.is_empty() {
                            profile.push(*a);
                        }
                        profile.push(*b);
                    } else if !profile.is_empty() {
                        out.extend(naves_core::railclear::earthwork_between(
                            &std::mem::take(&mut profile),
                            bed.width_m / 2.0,
                            &self.neighbours,
                            &road_height,
                        ));
                    }
                }
                if !profile.is_empty() {
                    out.extend(naves_core::railclear::earthwork_between(
                        &profile,
                        bed.width_m / 2.0,
                        &self.neighbours,
                        &road_height,
                    ));
                }
            }
        }
        out
    }

    /// What the vegetation keeps free besides the shaped beds (`shaped`, with the stretch of each piece in `ids`): the strips of
    /// the runs of track that contain a bridge (the bridge is not shaped, so these are the unshaped strips: a run holds the
    /// whole of its track where the width does not change, not only the span; kept free as decks, the 2 m beside a deck
    /// being narrower than the bed's 4 m, which is added first), and the line and half width of every bed
    /// of a track that is shaped but has no strip, because no piece of track was laid on it (it is painted as bed all the
    /// same). An abandoned line is a path and left out.
    #[must_use]
    pub fn keep_free(
        &self,
        shaped: &[RoadStrip],
        ids: &[String],
    ) -> (Vec<RoadStrip>, Vec<naves_core::surround::BedLine>) {
        let decks = self
            .bed_strips(&self.strips, false)
            .into_iter()
            .filter(|strip| !shaped.contains(strip))
            .collect();
        let laid: BTreeSet<&str> = shaped
            .iter()
            .flat_map(|strip| &strip.slots)
            .filter_map(|slot| ids.get(*slot))
            .map(String::as_str)
            .collect();
        let unlaid = self
            .beds
            .iter()
            .filter(|bed| bed.shaped && !bed.trackbed && !laid.contains(bed.stretch.as_str()))
            .map(|bed| (bed.points.clone(), bed.width_m / 2.0))
            .collect();
        (decks, unlaid)
    }

    /// [`RailTrack::bed_strips`] with no raise at the crossings.
    fn bed_strips_unraised(&self, strips: &[RoadStrip], shaped_only: bool) -> Vec<RoadStrip> {
        let widths: BTreeMap<&str, (f64, bool)> = self
            .beds
            .iter()
            .map(|b| (b.stretch.as_str(), (b.width_m, b.shaped)))
            .collect();
        let paths = self.path_stretches();
        bed_strips_with_paths(
            strips,
            &self.bed_stretches(),
            &|id| {
                widths
                    .get(id)
                    .filter(|(_, shaped)| *shaped || !shaped_only)
                    .map(|(width, _)| *width)
            },
            &|id| paths.contains(id),
        )
    }

    /// The raises of the beds under the crossing blocks of `sites` (half the road's width over the sine of the crossing angle and a
    /// metre, the ramps at the fill slope), and the test that a slot of the bed strips is on the site's own rail.
    fn bed_raises<'s>(
        &'s self,
        sites: &[(&'s CrossingSite, f64)],
    ) -> (
        Vec<naves_core::railbed::Raise>,
        impl Fn(usize, usize) -> bool + 's,
    ) {
        let raises = sites
            .iter()
            .map(|&(site, rise)| naves_core::railbed::Raise {
                at: site.at,
                half_m: crossing_half_m(site),
                rise,
                ramp_m: rise / naves_core::rail::RAIL_FILL_SLOPE,
            })
            .collect();
        let stretches = self.piece_stretches();
        let rails: Vec<String> = sites.iter().map(|(s, _)| s.rail.clone()).collect();
        let on = move |index: usize, slot: usize| {
            rails
                .get(index)
                .is_some_and(|rail| stretches.get(slot) == Some(rail))
        };
        (raises, on)
    }

    /// The grid solve's road `strips` (of `net`) with the hump of every level crossing that gets a block, and the parts of the road
    /// and of the beds around the crossings that the solved ground is shaped to again (ruling R50). The grid has one ground for the
    /// road and the rail, so the solve ties them at one height; the track is rigid and stays as solved, and the road rises to the
    /// block's top ([`naves_core::rail::crossing_rise_m`] above the rail's profile; inside a junction piece the rail heads, R58) over
    /// the width of the bed across it, with ramps
    /// at the road's own grade limit, as the joint solve's tie makes it. The bed under the block is raised as in
    /// [`RailTrack::bed_strips`]. The ties are read on the humped strips first (`check_ties`, ruling R57): a crossing
    /// whose tie the solve did not keep gets no block, and then no hump and no ground shaped to one (the rails stay buried there).
    pub fn crossing_humps(
        &mut self,
        net: &PlacedNetwork,
        strips: &[RoadStrip],
    ) -> (Vec<RoadStrip>, Vec<RoadStrip>) {
        let all: Vec<&CrossingCandidate> = self.candidates.iter().collect();
        let (humped, _) = self.humps_of(net, strips, &all);
        self.check_ties(Some((net, &humped)));
        let kept: Vec<&CrossingCandidate> = self
            .candidates
            .iter()
            .filter(|c| {
                if c.junction {
                    self.junction_sites.contains(&c.site)
                } else {
                    self.sites.contains(&c.site)
                }
            })
            .collect();
        self.humps_of(net, strips, &kept)
    }

    /// [`RailTrack::crossing_humps`] for the crossings `chosen`.
    fn humps_of(
        &self,
        net: &PlacedNetwork,
        strips: &[RoadStrip],
        chosen: &[&CrossingCandidate],
    ) -> (Vec<RoadStrip>, Vec<RoadStrip>) {
        let sites: Vec<(&CrossingSite, f64)> = chosen.iter().map(|c| (&c.site, c.rise())).collect();
        if sites.is_empty() {
            return (strips.to_vec(), Vec::new());
        }
        let roads: Vec<&str> = chosen.iter().map(|c| c.road.as_str()).collect();
        let widths: BTreeMap<&str, f64> = self
            .beds
            .iter()
            .map(|b| (b.stretch.as_str(), b.width_m))
            .collect();
        let road_raises: Vec<naves_core::railbed::Raise> = sites
            .iter()
            .zip(&roads)
            .map(|(&(site, rise), road)| {
                let bed = widths
                    .get(site.rail.as_str())
                    .copied()
                    .unwrap_or(RAIL_BED_SINGLE_M);
                let grade = net
                    .roads
                    .iter()
                    .find(|r| r.slot.stretch.split('|').any(|part| part == *road))
                    .map_or(naves_core::limits::grade_aim(Family::Asf1), |r| {
                        naves_core::limits::grade_aim(r.family)
                    });
                naves_core::railbed::Raise {
                    at: site.at,
                    half_m: bed / 2.0 / crossing_sine(site).max(MIN_CROSSING_SINE) + 0.5,
                    rise,
                    ramp_m: rise / grade,
                }
            })
            .collect();
        let on_road = |index: usize, slot: usize| {
            roads.get(index).is_some_and(|road| {
                net.roads
                    .get(slot)
                    .is_some_and(|r| r.slot.stretch.split('|').any(|part| part == *road))
            })
        };
        let humped = naves_core::railbed::raise_at_crossings(strips, &road_raises, &on_road);
        let mut ground = naves_core::railbed::raised_parts(strips, &road_raises, &on_road);
        let (bed_raises, on_bed) = self.bed_raises(&sites);
        let beds = self.bed_strips_unraised(&self.strips, true);
        ground.extend(naves_core::railbed::raised_parts(
            &beds,
            &bed_raises,
            &on_bed,
        ));
        (humped, ground)
    }
}

/// Whether the line of `stretch` runs against the OpenStreetMap way it was made from: stretches are stored in a canonical
/// direction (the lower node id first), the way's own direction is the one the tags (`railway:signal:position`, which side a
/// halt's platform is on) are read in. The first way of the stretch decides, and of its features the first part (lowest id): its first and last
/// point are placed along the stretch. A stretch with no feature of its way is not reversed.
fn runs_against_its_way(stretch: &naves_core::roadnet::Stretch, features: &[Feature]) -> bool {
    let Some(way) = stretch_ways(&stretch.id).first().copied() else {
        return false;
    };
    // one feature decides: the first part of the way (a way cut at the map's edge is several features, and the others may
    // lie on other stretches)
    let Some(part) = features
        .iter()
        .filter(|f| f.way_id == way)
        .min_by(|a, b| a.id.cmp(&b.id))
    else {
        return false;
    };
    let (Some(first), Some(last)) = (part.points.first(), part.points.last()) else {
        return false;
    };
    naves_core::rail::along_line(&stretch.points, *first)
        > naves_core::rail::along_line(&stretch.points, *last)
}

/// The sine of the angle between the road and the track at a crossing, 0 for lines along each other.
fn crossing_sine(site: &CrossingSite) -> f64 {
    (site.road_heading - site.rail_heading).sin().abs()
}

/// Half the length along the rail of the ground that follows a crossing's road: half the road's width over the sine of the crossing
/// angle, and a metre for the margin.
fn crossing_half_m(site: &CrossingSite) -> f64 {
    site.road_width / crossing_sine(site).max(MIN_CROSSING_SINE) / 2.0 + 1.0
}

/// The smallest sine of a crossing angle the block and the barriers are laid for: below it (about 12 degrees) the
/// lines are taken for this angle, so that nothing is placed hundreds of metres away.
const MIN_CROSSING_SINE: f64 = 0.2;

/// The farthest a barrier is moved along the road from the road's edge, in metres.
const BARRIER_ALONG_MAX_M: f64 = 40.0;

/// Where the two barriers of a crossing stand and which way they face: from the point on each edge of the road
/// (beside the carriageway by [`BARRIER_BESIDE_M`]) moved along the road until it is [`naves_core::rail::BARRIER_CLEAR_M`]
/// from the track's centre line, one on each side of the track. With `e` the edge offset, `u` the road's direction and `m`
/// the track's normal the move is `k = (±D − e·m) / (u·m)`; at 90 degrees it is `D`, at shallow angles it grows (limited
/// to [`BARRIER_ALONG_MAX_M`]), so that no barrier lands on the bed. The first is behind the crossing for a driver who goes
/// along the road (on the right, facing the driver), the second ahead of it.
fn barrier_spots(site: &CrossingSite) -> [((f64, f64), f64); 2] {
    let heading = site.road_heading;
    let along = (heading.sin(), heading.cos());
    let across = (heading.cos(), -heading.sin());
    let normal = (site.rail_heading.cos(), -site.rail_heading.sin());
    let um = along.0 * normal.0 + along.1 * normal.1;
    let nm = across.0 * normal.0 + across.1 * normal.1;
    let um = if um.abs() < MIN_CROSSING_SINE {
        MIN_CROSSING_SINE.copysign(um)
    } else {
        um
    };
    let beside = site.road_width / 2.0 + BARRIER_BESIDE_M;
    let spot = |edge: f64, side: f64, yaw: f64| {
        let target = side * naves_core::rail::BARRIER_CLEAR_M * um.signum();
        let k =
            ((target - edge * beside * nm) / um).clamp(-BARRIER_ALONG_MAX_M, BARRIER_ALONG_MAX_M);
        (
            (
                site.at.0 + edge * beside * across.0 + k * along.0,
                site.at.1 + edge * beside * across.1 + k * along.1,
            ),
            yaw,
        )
    };
    [
        spot(1.0, -1.0, heading + std::f64::consts::PI),
        spot(-1.0, 1.0, heading),
    ]
}

/// The height of the profile of the stretch `id` at the place of its own strips nearest to `at`: only the segments whose
/// piece (`stretch_of` gives the stretch of the piece a slot indexes, a junction piece's `a|b` id belongs to both) is on
/// the stretch are looked at, so another line close by is not mistaken for it. `None` where none is.
fn height_on<'a>(
    strips: &[RoadStrip],
    stretch_of: &dyn Fn(usize) -> Option<&'a str>,
    id: &str,
    at: (f64, f64),
) -> Option<f64> {
    let mut best: Option<(f64, f64)> = None;
    for strip in strips {
        for (k, pair) in strip.joints.windows(2).enumerate() {
            let [a, b] = pair else { continue };
            let on = strip
                .slots
                .get(k)
                .and_then(|slot| stretch_of(*slot))
                .is_some_and(|s| s.split('|').any(|part| part == id));
            if !on {
                continue;
            }
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let length2 = dx * dx + dy * dy;
            let t = if length2 > 0.0 {
                (((at.0 - a.0) * dx + (at.1 - a.1) * dy) / length2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let gap = (at.0 - a.0 - t * dx).hypot(at.1 - a.1 - t * dy);
            if gap.is_finite() && best.is_none_or(|(g, _)| gap < g) {
                best = Some((gap, a.2 + t * (b.2 - a.2)));
            }
        }
    }
    best.map(|(_, height)| height)
}

/// The spans that make a bridge of every road that passes over a rail without being one (see
/// [`classify_crossings`]): a span of the longest bridge model of the road's family, centred on the crossing, as a bridge
/// over a dip is.
fn separation_spans(
    widened: &RoadGraph,
    rails: &naves_core::roadnet::Rails,
    base: &Heightmap,
    nodes: &[naves_core::railgraph::RailNode],
    catalog: &PieceCatalog,
    junctions: &[Junction],
) -> Vec<naves_core::roadnet::BridgeSpan> {
    let joined = join_rails(widened, rails);
    classify_crossings(&joined, base, nodes, junctions)
        .iter()
        .filter_map(|c| {
            let RailCrossing::RoadOver {
                road,
                at,
                bridge: false,
                ..
            } = *c
            else {
                return None;
            };
            let stretch = joined.stretches.get(road)?;
            let index = widened.stretches.iter().position(|s| s.id == stretch.id)?;
            let length = model_length(catalog, stretch.family)?;
            let along = naves_core::rail::along_line(&stretch.points, at);
            Some(naves_core::roadnet::BridgeSpan {
                stretch: index,
                from_m: along - length / 2.0,
                to_m: along + length / 2.0,
            })
        })
        .collect()
}

/// The spans that make a bridge of every rail that passes over a road without being one (see [`classify_crossings`]): a
/// span of the length of the longest rail bridge model, centred on the crossing, cut from the rail's stretch (`spans`
/// index `rails.stretches`). An abandoned line (`trackbed`) gets none: it has no track to carry over.
fn rail_separation_spans(
    widened: &RoadGraph,
    rails: &naves_core::roadnet::Rails,
    base: &Heightmap,
    nodes: &[naves_core::railgraph::RailNode],
    catalog: &PieceCatalog,
    junctions: &[Junction],
    trackbed: &dyn Fn(&naves_core::roadnet::Stretch) -> bool,
) -> Vec<naves_core::roadnet::BridgeSpan> {
    let joined = join_rails(widened, rails);
    let long = naves_core::water::bridges::longest_rail_bridge_m(catalog).unwrap_or(0.0);
    classify_crossings(&joined, base, nodes, junctions)
        .iter()
        .filter_map(|c| {
            let RailCrossing::RailOver {
                rail,
                at,
                bridge: false,
                ..
            } = *c
            else {
                return None;
            };
            let stretch = joined.stretches.get(rail)?;
            if trackbed(stretch)
                || stretch.family != naves_core::catalog::Family::Rail
                || long <= 0.0
            {
                return None;
            }
            let length = long;
            let index = rails.stretches.iter().position(|s| s.id == stretch.id)?;
            let along = naves_core::rail::along_line(&stretch.points, at);
            Some(naves_core::roadnet::BridgeSpan {
                stretch: index,
                from_m: along - length / 2.0,
                to_m: along + length / 2.0,
            })
        })
        .collect()
}

/// The `rail_in_water` findings of `found` that `reported` does not have yet: a trackbed that was interrupted in water has been
/// reported there, and what is left of the same stretch in the water within [`TRACKBED_CUT_MARGIN_M`] twice over (a
/// bit of a metre where a cut cannot reach a line's end) is the same site. Another stretch there is not.
fn water_findings_not_reported(reported: &[Violation], found: Vec<Violation>) -> Vec<Violation> {
    // the stretch id: the word before " stands in water"
    let stretch_of = |v: &Violation| {
        v.message
            .split(" stands in water")
            .next()
            .and_then(|head| head.rsplit(' ').next())
            .unwrap_or_default()
            .to_string()
    };
    let before: Vec<((f64, f64), String)> = reported
        .iter()
        .filter(|v| v.rule == Rule::RailInWater)
        .map(|v| (v.at, stretch_of(v)))
        .collect();
    found
        .into_iter()
        .filter(|v| {
            let stretch = stretch_of(v);
            !before.iter().any(|(at, id)| {
                *id == stretch
                    && (at.0 - v.at.0).hypot(at.1 - v.at.1) <= 2.0 * TRACKBED_CUT_MARGIN_M
            })
        })
        .collect()
}

/// The vehicle roads at each node of `graph`, bridges and tunnels too: a node only one of them reaches is a road's end.
fn road_degrees(graph: &RoadGraph) -> BTreeMap<i64, usize> {
    let mut degree: BTreeMap<i64, usize> = BTreeMap::new();
    for s in graph
        .stretches
        .iter()
        .filter(|s| s.drivable && !s.family.is_rail())
    {
        *degree.entry(s.start).or_default() += 1;
        *degree.entry(s.end).or_default() += 1;
    }
    degree
}

/// The road stretch `s` as the clearance sees it: its line, half its width and which of its ends are true ends (`degree`,
/// from [`road_degrees`]).
fn road_neighbour(
    s: &naves_core::roadnet::Stretch,
    degree: &BTreeMap<i64, usize>,
) -> naves_core::railclear::Neighbour {
    let end = |node: i64| degree.get(&node).copied().unwrap_or(0) <= 1;
    naves_core::railclear::Neighbour {
        line: s.points.clone(),
        half_width: s.family.width_m() / 2.0,
        ends: [end(s.start), end(s.end)],
    }
}

/// The `road_rail_conflict` findings for the rail lines that the widening moved across a road beside them: where the
/// OpenStreetMap lines do not cross there is no level crossing (no block, barriers or tie), and the road and the railway
/// overlap.
///
/// Where the road is one OpenStreetMap draws ending at the track ([`ends_at_track`]) and the widened curve passes over that
/// end, the place is the contact of a road end on the track, which the corridor step holds as it holds a crossing: a
/// `corridor_exception` of cause [`naves_core::corridor::Cause::Crossing`], held by the road (task 16 B3d, class C), not a
/// defect of the step.
fn false_crossing_violations(
    roads: &RoadGraph,
    rails: &naves_core::roadnet::Rails,
) -> Vec<Violation> {
    let degree = road_degrees(roads);
    naves_core::roadnet::false_rail_crossings(roads, rails)
        .into_iter()
        .map(|f| {
            let road = roads
                .stretches
                .iter()
                .find(|s| s.id == f.road)
                .map(|s| road_neighbour(s, &degree));
            let rail = rails
                .osm_lines
                .get(&f.rail)
                .or_else(|| {
                    rails
                        .stretches
                        .iter()
                        .find(|s| s.id == f.rail)
                        .map(|s| &s.points)
                });
            match road.zip(rail) {
                Some((road, rail)) if ends_at_track(&road, f.at, rail) => Violation {
                    rule: Rule::CorridorException,
                    at: f.at,
                    message: format!(
                        "railway stretch {} and road {} meet at ({:.1}, {:.1}), where OpenStreetMap draws the road as a \
                         dead end at the track: the clearance counts its end as a crossing at its foot, and the railway's \
                         widened curve passes over that end. connect the road to the track with a level crossing in the \
                         data, or end it short of the track in the editor",
                        f.rail, f.road, f.at.0, f.at.1
                    ),
                },
                _ => Violation {
                    rule: Rule::RoadRailConflict,
                    at: f.at,
                    message: format!(
                        "road stretch {} runs beside railway stretch {}: the railway's widened curve cuts across it where \
                         the OpenStreetMap lines do not cross (no level crossing is made)",
                        f.road, f.rail
                    ),
                },
            }
        })
        .collect()
}

/// Whether a crossing at `at` of a moved rail line with the road `road` lies on the end of a road that OpenStreetMap draws
/// ending at the track: a true end of the road (a node no other road meets) stops within its half width and 5 m of the rail's
/// line of OpenStreetMap `rail` ([`naves_core::railclear::Neighbour::ends_at`], the clearance's own rule), and `at` lies within
/// as much of that end along the road. A road that goes on at a junction there is no such end.
fn ends_at_track(
    road: &naves_core::railclear::Neighbour,
    at: (f64, f64),
    rail: &[(f64, f64)],
) -> bool {
    let reach = road.end_reach_m();
    let length = polyline_length_m(&road.line);
    let along = naves_core::rail::along_line(&road.line, at);
    [(0, along), (1, length - along)]
        .into_iter()
        .any(|(end, from_end)| from_end <= reach && road.ends_at(end, rail))
}

/// How far a trackbed is interrupted beyond a run it cannot keep (a cut or fill over
/// [`naves_core::rail::RAIL_EARTHWORK_REPORT_M`], ground in water), in metres.
const TRACKBED_CUT_MARGIN_M: f64 = 10.0;

/// `track` (the rails placed again after a cut) with the count of curves the first placement widened: the lines it was
/// given are widened already, so it widens none and would report none. It is judged on the first placement, not on the one
/// just before it, so that a loss in an earlier placement after a cut is still told when a later one runs (see
/// [`lost_stretches`]).
fn carry_widening(before: Option<RailTrack>, mut track: RailTrack) -> RailTrack {
    if let Some(before) = before {
        track.widened_curves += before.widened_curves;
        track.widen_unreached += before.widen_unreached;
        track.widen_max_move_m = track.widen_max_move_m.max(before.widen_max_move_m);
        track.first_carried = if before.first_carried.is_empty() {
            before
                .sets
                .keys()
                .map(|id| base_id(id).to_owned())
                .collect()
        } else {
            before.first_carried
        };
        let lost = lost_stretches(&track.first_carried, &track);
        track.violations.extend(lost);
        track.clearance_before = before.clearance_before;
    }
    track
}

/// The line each stretch of `rails` falls back to where the line the first fit chose no longer fits from the pose it is
/// placed from now (a placement after a cut, task 16 B3d): the widenings of its line of OpenStreetMap where the stretch is
/// still the whole of it (its ends are that line's ends, compared bit for bit: a part keeps the very points of the line it
/// was cut from), and the widenings of the chosen line itself otherwise — a part a bridge span cut out of a stretch, a
/// stretch whose ends the corridor step moved (inside a chain the railway moved as a whole), a stretch the fit laid on its
/// drawn line. Bridges, tunnels and trackbeds (`trackbed`) keep their line and have none.
fn fallback_lines(
    rails: &naves_core::roadnet::Rails,
    trackbed: &dyn Fn(&naves_core::roadnet::Stretch) -> bool,
) -> BTreeMap<String, Vec<(f64, f64)>> {
    let bits = |p: Option<&(f64, f64)>| p.map(|p| (p.0.to_bits(), p.1.to_bits()));
    rails
        .stretches
        .iter()
        .filter(|s| !(s.bridge || s.tunnel || trackbed(s)))
        .map(|s| {
            let line = rails
                .osm_lines
                .get(&s.id)
                .filter(|osm| {
                    bits(osm.first()) == bits(s.points.first())
                        && bits(osm.last()) == bits(s.points.last())
                })
                .unwrap_or(&s.points);
            (s.id.clone(), line.clone())
        })
        .collect()
}

/// The id of the stretch a part cut into bridge spans came from: `<id>` of `<id>/bridgeN` and `<id>/afterN`.
fn base_id(id: &str) -> &str {
    id.split('/').next().unwrap_or(id)
}

/// The `rail_stretch_lost` findings of a placement `after` that fitted the track again after a cut into bridge spans: every
/// stretch of `after` — a whole stretch or a part cut out of one — whose stretch carried pieces in the first placement
/// (`first`, by the id before the cut) and of which `after` lays nothing, at the middle of its line. Each part is told on its
/// own, so a stretch that keeps its first part and loses the one after a new bridge is told too. The `rail_gap` of the
/// stretch says why the fit failed; this says that it had laid the track before (task 16 B3d).
fn lost_stretches(first: &BTreeSet<String>, after: &RailTrack) -> Vec<Violation> {
    after
        .rails
        .stretches
        .iter()
        .filter(|s| first.contains(base_id(&s.id)) && !after.sets.contains_key(&s.id))
        .map(|s| {
            let id = &s.id;
            let length = polyline_length_m(&s.points);
            let at = naves_core::rail::point_along(&s.points, length / 2.0);
            Violation {
                rule: Rule::RailStretchLost,
                at,
                message: format!(
                    "railway stretch {id} ({length:.0} m) carried track before its lines were cut into bridge spans, but \
                     the track fitted again leaves it out: its rail_gap says why the fit failed"
                ),
            }
        })
        .collect()
}

/// What a place of an abandoned railway lies in that interrupts its trackbed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UnderTrackbed {
    /// A lake, or a river as OpenStreetMap draws its area.
    Water,
    /// The bed of a river as it is built.
    RiverBed,
}

/// Where a trackbed comes into the water and where it leaves it, and which water that is.
type TrackbedInWater = ((f64, f64), (f64, f64), UnderTrackbed);

/// Where the trackbeds (abandoned lines, `trackbed` tells) of `rails` cannot be kept: the rail's profile solved over the
/// ground (`strips`, the strips of the pieces of `ids`) holds a cut or fill of more than
/// [`naves_core::rail::RAIL_EARTHWORK_REPORT_M`] (a valley whose bridge is gone), or the line lies in water (`in_water`).
/// An abandoned line is a path on the old line, not track: there it is interrupted like at a bridge gap (no profile, no
/// bed, no path), over the run and [`TRACKBED_CUT_MARGIN_M`] on both sides. Returns the spans (indexing
/// `rails.stretches`) and a finding for each run: `rail_earthwork_large` (the line would need that cut or fill) or
/// `rail_in_water` (the line stands in water), or `trackbed_gives_way` where that is the bed of a river.
fn trackbed_cuts(
    rails: &naves_core::roadnet::Rails,
    trackbed: &dyn Fn(&naves_core::roadnet::Stretch) -> bool,
    strips: &[RoadStrip],
    ids: &[String],
    base: &Heightmap,
    in_water: &dyn Fn((f64, f64)) -> Option<UnderTrackbed>,
) -> (Vec<naves_core::roadnet::BridgeSpan>, Vec<Violation>) {
    let mut spans = Vec::new();
    let mut found = Vec::new();
    let span_of = |index: usize, first: (f64, f64), last: (f64, f64)| {
        let line = rails.stretches.get(index)?;
        let (a, b) = (
            naves_core::rail::along_line(&line.points, first),
            naves_core::rail::along_line(&line.points, last),
        );
        Some(naves_core::roadnet::BridgeSpan {
            stretch: index,
            from_m: a.min(b) - TRACKBED_CUT_MARGIN_M,
            to_m: a.max(b) + TRACKBED_CUT_MARGIN_M,
        })
    };
    for large in large_earthwork(strips, ids, base) {
        let Some(index) = rails
            .stretches
            .iter()
            .position(|s| s.id == large.stretch && trackbed(s) && !s.bridge && !s.tunnel)
        else {
            continue;
        };
        spans.extend(span_of(index, large.ends.0, large.ends.1));
        found.push(Violation {
            rule: Rule::RailEarthworkLarge,
            at: large.at,
            message: format!(
                "abandoned railway stretch {} would need a {} of {:.1} m to keep the rail profile: its trackbed is \
                 interrupted there (no bed, no path)",
                large.stretch,
                if large.fill { "fill" } else { "cut" },
                large.depth_m
            ),
        });
    }
    for (index, stretch) in rails.stretches.iter().enumerate() {
        if !trackbed(stretch) || stretch.bridge || stretch.tunnel {
            continue;
        }
        let mut run: Option<TrackbedInWater> = None;
        let mut wet_runs = Vec::new();
        for pair in stretch.points.windows(2) {
            let [a, b] = pair else { continue };
            let length = (b.0 - a.0).hypot(b.1 - a.1);
            if !length.is_finite() {
                continue;
            }
            let looks = (length / naves_core::validate::RAIL_WATER_STEP_M)
                .ceil()
                .clamp(1.0, 10_000.0);
            let mut k = 0.0;
            while k <= looks {
                let t = k / looks;
                let at = (a.0 + t * (b.0 - a.0), a.1 + t * (b.1 - a.1));
                if let Some(under) = in_water(at) {
                    run = Some(run.map_or((at, at, under), |(first, _, under)| (first, at, under)));
                } else {
                    wet_runs.extend(run.take());
                }
                k += 1.0;
            }
        }
        wet_runs.extend(run);
        for (first, last, under) in wet_runs {
            spans.extend(span_of(index, first, last));
            let (rule, why) = match under {
                UnderTrackbed::Water => {
                    (Rule::RailInWater, "stands in water with no bridge over it")
                }
                UnderTrackbed::RiverBed => (
                    Rule::TrackbedGivesWay,
                    "lies in the bed of a river and gives way to it",
                ),
            };
            found.push(Violation {
                rule,
                at: first,
                message: format!(
                    "abandoned railway stretch {} {why}: its trackbed is interrupted there (no bed, no path)",
                    stretch.id
                ),
            });
        }
    }
    (spans, found)
}

/// The ids of the ways of `features` that are an abandoned, disused or razed line (a trackbed only).
fn trackbed_ways(features: &[Feature]) -> BTreeSet<i64> {
    features
        .iter()
        .filter(|f| {
            matches!(
                f.kind,
                FeatureKind::Rail {
                    trackbed_only: true,
                    ..
                }
            )
        })
        .map(|f| f.way_id)
        .collect()
}

/// The longest straight of the chain of a trackbed, in metres: about a piece of track.
const TRACKBED_PIECE_M: f64 = 25.0;

/// The profile pieces of a trackbed (an abandoned line has no track pieces): its line cut into straights of at most
/// [`TRACKBED_PIECE_M`], as pieces of the stretch with no model. They give the line a rail profile (the same limits as
/// track) and the terrain its bed; no object is made of them. A point less than a metre from the one before it is
/// dropped.
fn trackbed_chain(stretch: &naves_core::roadnet::Stretch) -> Vec<PlacedRoad> {
    let mut points: Vec<(f64, f64)> = Vec::new();
    for &p in &stretch.points {
        if !(p.0.is_finite() && p.1.is_finite()) {
            continue;
        }
        if points
            .last()
            .is_none_or(|q| (p.0 - q.0).hypot(p.1 - q.1) >= 1.0)
        {
            points.push(p);
        }
    }
    let mut chain = Vec::new();
    for pair in points.windows(2) {
        let [a, b] = pair else { continue };
        let length = (b.0 - a.0).hypot(b.1 - a.1);
        let heading = (b.0 - a.0).atan2(b.1 - a.1);
        let parts = (length / TRACKBED_PIECE_M).ceil().clamp(1.0, 10_000.0);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "clamped to 1..=10000 above"
        )]
        let parts = parts as u32;
        for i in 0..parts {
            let at = |k: u32| {
                let t = f64::from(k) / f64::from(parts);
                naves_core::roadfit::Pose {
                    x: a.0 + t * (b.0 - a.0),
                    y: a.1 + t * (b.1 - a.1),
                    heading,
                }
            };
            let Ok(index) = u32::try_from(chain.len()) else {
                return chain;
            };
            chain.push(PlacedRoad {
                slot: naves_core::roadplace::Slot {
                    stretch: stretch.id.clone(),
                    index,
                },
                kind: PlacedKind::Piece,
                family: stretch.family,
                drivable: false,
                model: String::new(),
                origin: at(i),
                start: at(i),
                end: at(i + 1),
                width: RAIL_BED_SINGLE_M,
                scale: 1.0,
                abreast: 1,
            });
        }
    }
    chain
}

/// Adds the bed of every stretch of `rails` that is not a tunnel to `track`, and for a trackbed (an abandoned line has no
/// pieces) a chain of short straights along its line, so that it has a profile like any other rail and gets its bed.
/// `tags` tell (trackbed only, spur or industrial, tracks) of a stretch.
fn add_beds(
    track: &mut RailTrack,
    rails: &naves_core::roadnet::Rails,
    tags: &dyn Fn(&naves_core::roadnet::Stretch) -> (bool, bool, u8),
) {
    for stretch in &rails.stretches {
        if stretch.tunnel {
            continue;
        }
        let (trackbed, _, tracks) = tags(stretch);
        // an interrupted part and a bridge of an abandoned line have no trackbed
        if trackbed && !stretch.bridge {
            track.trackbed_m += polyline_length_m(&stretch.points);
        }
        track.beds.push(RailBed {
            stretch: stretch.id.clone(),
            points: stretch.points.clone(),
            width_m: if tracks >= 2 {
                RAIL_BED_DOUBLE_M
            } else {
                RAIL_BED_SINGLE_M
            },
            shaped: !stretch.bridge,
            trackbed,
        });
        // an abandoned line over a bridge has no bridge: its trackbed ends at the gap (`rail_bridge_not_built`)
        if trackbed && !stretch.bridge {
            let chain = trackbed_chain(stretch);
            if !chain.is_empty() {
                track.chains.push(chain);
            }
        }
    }
}

/// The `rail_bridge_not_built` findings: an abandoned line (trackbed only) that is a bridge in OpenStreetMap gets no
/// bridge, so its trackbed ends at the gap on both sides (it has no profile, no bed and no path there). One finding for
/// each gap, a run of such stretches that meet end to end, at the first point of its first stretch (the lowest id), naming
/// the stretches. `tags` tell (trackbed only, spur or industrial, tracks) of a stretch.
fn trackbed_bridge_gaps(
    rails: &naves_core::roadnet::Rails,
    tags: &dyn Fn(&naves_core::roadnet::Stretch) -> (bool, bool, u8),
) -> Vec<Violation> {
    let gaps: Vec<&naves_core::roadnet::Stretch> = rails
        .stretches
        .iter()
        .filter(|s| s.bridge && !s.tunnel && tags(s).0 && !rails.interrupted.contains(&s.id))
        .collect();
    // runs: stretches that share an end node (not a cut end) belong to one gap
    let mut group: Vec<usize> = (0..gaps.len()).collect();
    for i in 0..gaps.len() {
        for j in i + 1..gaps.len() {
            let (Some(a), Some(b)) = (gaps.get(i), gaps.get(j)) else {
                continue;
            };
            let shared = [a.start, a.end]
                .iter()
                .any(|n| *n != naves_core::roadnet::NO_NODE && (*n == b.start || *n == b.end));
            if shared {
                let (ri, rj) = (
                    group.get(i).copied().unwrap_or(i),
                    group.get(j).copied().unwrap_or(j),
                );
                let (keep, drop) = (ri.min(rj), ri.max(rj));
                for g in &mut group {
                    if *g == drop {
                        *g = keep;
                    }
                }
            }
        }
    }
    let mut out = Vec::new();
    for (i, stretch) in gaps.iter().enumerate() {
        if group.get(i) != Some(&i) {
            continue;
        }
        let members: Vec<&str> = gaps
            .iter()
            .enumerate()
            .filter(|(k, _)| group.get(*k) == Some(&i))
            .map(|(_, s)| s.id.as_str())
            .collect();
        out.push(Violation {
            rule: Rule::RailBridgeNotBuilt,
            at: stretch.points.first().copied().unwrap_or_default(),
            message: format!(
                "abandoned railway stretch {} is a bridge in OpenStreetMap: no bridge is built and its trackbed ends at the \
                 gap",
                members.join(", ")
            ),
        });
    }
    out
}

/// How far past the map's edge the end of a rail piece may lie, in metres: the lateral tolerance of the fit
/// (a stretch cut at the edge ends on it, give or take what the fit misses).
const EDGE_SLACK_M: f64 = 1.0;

/// What counts as on the map for an object's own position, in metres: only rounding.
const EDGE_EPS_M: f64 = 1e-6;

/// Whether a point lies on the map, which reaches from 0 to `map_m` on both axes, give or take `slack` metres.
fn on_the_map(at: (f64, f64), map_m: f64, slack: f64) -> bool {
    (-slack..=map_m + slack).contains(&at.0) && (-slack..=map_m + slack).contains(&at.1)
}

/// The length of a polyline in metres.
fn polyline_length_m(points: &[(f64, f64)]) -> f64 {
    points
        .windows(2)
        .map(|p| match p {
            [a, b] => (b.0 - a.0).hypot(b.1 - a.1),
            _ => 0.0,
        })
        .sum()
}

/// Leaves out the pieces of the placed rail `lines` from the first one that is not on the map (the model's origin or its
/// end beyond the edge, [`EDGE_SLACK_M`] allowed) to the end of its stretch: a chain of bridge models that covers its line
/// may reach one model past the cut at the map's edge. The stretch then ends where its last piece does (`end`, `gap_m`
/// from the end of its line in `stretches`) and is not closed. A `rail_gap` finding for each stretch that lost pieces, at
/// the first piece left out, with how many; the ids of those stretches are returned as well.
fn clip_to_map(
    lines: &mut [naves_core::roadplace::RailLine],
    map_m: f64,
    stretches: &[naves_core::roadnet::Stretch],
) -> (Vec<Violation>, BTreeSet<String>) {
    let mut out = Vec::new();
    let mut clipped = BTreeSet::new();
    let _collect_span = tracing::debug_span!("fn.generate.clip_to_map").entered();
    for line in lines {
        let Ok(placed) = line.outcome.as_mut() else {
            continue;
        };
        let Some(first) = placed.pieces.iter().position(|p| {
            !on_the_map((p.origin.x, p.origin.y), map_m, EDGE_EPS_M)
                || !on_the_map((p.end.x, p.end.y), map_m, EDGE_SLACK_M)
        }) else {
            continue;
        };
        let at = placed
            .pieces
            .get(first)
            .map_or((0.0, 0.0), |p| (p.origin.x, p.origin.y));
        let dropped = placed.pieces.len() - first;
        // where the stretch ends now: the end of the piece before the first one left out, or the start of that piece
        if let Some(start) = placed.pieces.get(first).map(|p| p.start) {
            placed.end = first
                .checked_sub(1)
                .and_then(|k| placed.pieces.get(k))
                .map_or(start, |p| p.end);
        }
        placed.pieces.truncate(first);
        placed.closed = false;
        let line_end = stretches
            .iter()
            .find(|s| s.id == line.stretch)
            .and_then(|s| {
                if line.reversed {
                    s.points.first()
                } else {
                    s.points.last()
                }
            });
        if let Some(goal) = line_end {
            placed.gap_m = (placed.end.x - goal.0).hypot(placed.end.y - goal.1);
        }
        clipped.insert(line.stretch.clone());
        out.push(Violation {
            rule: Rule::RailGap,
            at,
            message: format!(
                "railway stretch {} reaches over the edge of the map: {dropped} piece(s) there are not placed",
                line.stretch
            ),
        });
    }
    (out, clipped)
}

/// Removes the objects of `objects` that stand outside the map (crossing blocks, barriers, signals, platforms and the
/// rest that are made from a line's position), with a `rail_gap` finding for each stretch that lost some.
fn drop_outside_the_map(objects: &mut Vec<GeneratedObject>, map_m: f64) -> Vec<Violation> {
    let mut lost: BTreeMap<String, ((f64, f64), usize)> = BTreeMap::new();
    objects.retain(|o| {
        if on_the_map((o.x, o.y), map_m, EDGE_EPS_M) {
            return true;
        }
        lost.entry(o.id.feature.clone())
            .or_insert(((o.x, o.y), 0))
            .1 += 1;
        false
    });
    lost.into_iter()
        .map(|(stretch, (at, n))| Violation {
            rule: Rule::RailGap,
            at,
            message: format!(
                "railway stretch {stretch} has {n} object(s) beyond the edge of the map: they are not placed"
            ),
        })
        .collect()
}

/// The nodes where a stretch of a railway must close exactly (no slack in the fit): the nodes of level crossings and the nodes
/// that a road and a railway share.
fn strict_nodes(
    rails: &naves_core::roadnet::Rails,
    nodes: &[naves_core::railgraph::RailNode],
) -> BTreeSet<i64> {
    let tagged = nodes.iter().filter(|n| {
        matches!(
            n.tags.get("railway").map(String::as_str),
            Some("level_crossing" | "crossing")
        )
    });
    tagged
        .map(|n| n.id)
        .chain(rails.shared.iter().map(|(_, id)| *id))
        .collect()
}

/// Whether the rail stretch `stretch` is a spur or an industrial line, where the fit may use the small set (see the switches of
/// [`place_rails`]): any of its ways is tagged `service=spur` or is one of the ways `industrial` names.
fn spur_or_industrial(
    stretch: &naves_core::roadnet::Stretch,
    features: &[Feature],
    industrial: &BTreeSet<i64>,
) -> bool {
    stretch_ways(&stretch.id).iter().any(|way| {
        industrial.contains(way)
            || features.iter().any(|feature| {
                feature.way_id == *way
                    && matches!(&feature.kind, FeatureKind::Rail { service, .. }
                        if service.as_deref() == Some("spur"))
            })
    })
}

/// Whether the rail stretch `stretch` is the trackbed of an abandoned line (see the switches of [`place_rails`]): any of its
/// ways is (`railway=abandoned`, `disused` or `razed`).
fn trackbed(stretch: &naves_core::roadnet::Stretch, features: &[Feature]) -> bool {
    stretch_ways(&stretch.id).iter().any(|way| {
        features.iter().any(|feature| {
            feature.way_id == *way
                && matches!(
                    &feature.kind,
                    FeatureKind::Rail {
                        trackbed_only: true,
                        ..
                    }
                )
        })
    })
}

/// The platforms of the railway points `platforms` as the corridor step measures them (spec 4.1, ruling R43): the stretch of
/// track whose side each lies on, the part of that stretch's line it runs along, its side and how far its far edge stands from
/// the track's centre line. Laid as the placement lays them beside the track ([`RailTrack::set_points`]).
fn platform_lines(
    graph: &RoadGraph,
    rails: &naves_core::roadnet::Rails,
    (nodes, platforms, features): PointSources<'_>,
) -> Vec<crate::corridor_stage::PlatformLine> {
    let mut layout = RailTrack::default();
    layout.set_points(&join_rails(graph, rails), nodes, platforms, features);
    let made = naves_core::rail::point_objects_with(
        &layout.point_lines,
        &layout.points,
        &layout.platforms,
        &|_, _| Some(0.0),
        &|_, _| None,
    );
    // the pieces of one platform follow each other, its first piece first
    let mut lines: Vec<(String, Vec<(f64, f64)>)> = Vec::new();
    for m in made.objects.iter().filter(|m| m.platform_piece) {
        match lines.last_mut() {
            Some((own, line)) if !m.platform && *own == m.object.id.feature => {
                line.push((m.object.x, m.object.y));
            }
            _ => lines.push((m.object.id.feature.clone(), vec![(m.object.x, m.object.y)])),
        }
    }
    let mut out = Vec::new();
    for (own, line) in lines {
        let Some(stretch) = rails.stretches.iter().find(|s| s.id == own) else {
            continue;
        };
        let distances: Vec<f64> = line
            .iter()
            .filter_map(|p| naves_core::railclear::distance_to(*p, &stretch.points))
            .collect();
        if line.len() < 2 || distances.is_empty() {
            continue;
        }
        #[expect(
            clippy::cast_precision_loss,
            reason = "a count of platform pieces, far below 2^52"
        )]
        let offset = distances.iter().sum::<f64>() / distances.len() as f64;
        let middle = middle_of_line(&line);
        let Some(middle) = middle else {
            continue;
        };
        let along = naves_core::rail::along_line(&stretch.points, middle);
        let (some, other) = (
            naves_core::rail::point_along(&stretch.points, (along - 1.0).max(0.0)),
            naves_core::rail::point_along(&stretch.points, along + 1.0),
        );
        let (dir, at) = ((other.0 - some.0, other.1 - some.1), other);
        // the side `naves_core::corridor` measures with: the sign of `dir × (middle − at)`, positive for the left
        let left = dir.0 * (middle.1 - at.1) - dir.1 * (middle.0 - at.0) > 0.0;
        let places: Vec<f64> = line
            .iter()
            .map(|p| naves_core::rail::along_line(&stretch.points, *p))
            .collect();
        out.push(crate::corridor_stage::PlatformLine {
            own,
            from_m: places.iter().copied().fold(f64::INFINITY, f64::min),
            to_m: places.iter().copied().fold(f64::NEG_INFINITY, f64::max),
            side: if left {
                naves_core::corridor::Side::Left
            } else {
                naves_core::corridor::Side::Right
            },
            far_m: offset + naves_core::rail::PLATFORM_HALF_WIDTH_M,
        });
    }
    out.sort_by(
        |a: &crate::corridor_stage::PlatformLine, b: &crate::corridor_stage::PlatformLine| {
            a.own
                .cmp(&b.own)
                .then(a.from_m.total_cmp(&b.from_m))
                .then(a.to_m.total_cmp(&b.to_m))
        },
    );
    out
}

/// The middle of a line by its length, in map metres: the point half way along it.
fn middle_of_line(line: &[(f64, f64)]) -> Option<(f64, f64)> {
    let half = naves_core::roadnet::polyline_length(line) / 2.0;
    if !half.is_finite() || half <= 0.0 {
        return line.first().copied();
    }
    Some(naves_core::rail::point_along(line, half))
}

/// The railways with every track pulled aside where a platform of a station lacks the room it needs beside it (rulings R43 and
/// R54). Two stretches of track are no corridor pair (spec 4.1): the rail stage owns the spacing of track, so the room a platform
/// needs — which is its own, not a road's — is made here, before the corridor step fits the track (plan Task 12).
///
/// The room to a **road** is no longer made here: the corridor step moves the lines for it (spec 5.3), which is why only the
/// platform's needs are given to the pull.
fn platform_pull_rails(
    graph: &RoadGraph,
    rails: &naves_core::roadnet::Rails,
    (nodes, platforms, features): PointSources<'_>,
    base: &Heightmap,
    tracks: &dyn Fn(&naves_core::roadnet::Stretch) -> u8,
) -> naves_core::roadnet::Rails {
    let roads = RailRoads::from_graph(graph, rails, base).with_platforms(
        graph,
        rails,
        (nodes, platforms, features),
    );
    let mut out = rails.clone();
    let mut pulled = 0_usize;
    for stretch in &mut out.stretches {
        // a trackbed, a bridge and a tunnel carry no track to move, and a platform is never laid beside them
        if !(stretch.bridge
            || stretch.tunnel
            || !naves_core::catalog::Family::RAILS.contains(&stretch.family))
        {
            let bed = if tracks(stretch) >= 2 {
                RAIL_BED_DOUBLE_M
            } else {
                RAIL_BED_SINGLE_M
            };
            let targets = roads.around.targets_with(
                &stretch.points,
                bed / 2.0,
                naves_core::railclear::RAIL_ROAD_CLEARANCE_M,
                &|i| {
                    if i < roads.road_count {
                        naves_core::railclear::Need::Nothing
                    } else {
                        roads.need(stretch, bed, i)
                    }
                },
            );
            if let Some((line, _)) =
                naves_core::railclear::platform_pull(&stretch.points, &roads.around, &targets)
            {
                // the line of OpenStreetMap stays on record: the pulled line is never taken for it
                out.osm_lines
                    .entry(stretch.id.clone())
                    .or_insert_with(|| stretch.points.clone());
                stretch.points = naves_core::smooth::simplify_line(&line, PUSHED_SIMPLIFY_M);
                pulled += 1;
            }
        }
    }
    if pulled > 0 {
        tracing::debug!(
            tracks = pulled,
            "pulled the track aside for the platforms beside it"
        );
    }
    out
}

/// The `rail_gap` of a stretch that ends its line off the end of its line: the pieces of its set do not add up to its length. A
/// stretch in the middle of a line only ends off its OpenStreetMap node (the next stretch starts where it ends), and one that
/// ends at a cut of the data at the edge of the map runs off the map there (R30): nothing is told for either.
fn closure_miss(
    stretch: &str,
    (ends_line, map_edge_end): (bool, bool),
    placed: &naves_core::roadplace::RailPlaced,
) -> Option<Violation> {
    (!placed.closed && ends_line && !map_edge_end).then(|| Violation {
        rule: Rule::RailGap,
        at: (placed.end.x, placed.end.y),
        message: format!(
            "railway stretch {} ends {:.2} m from its line: the pieces of the {} do not add up to \
             its length; the track is kept",
            stretch,
            placed.gap_m,
            if placed.set == naves_core::catalog::Family::RailSmall {
                "small set"
            } else {
                "standard set"
            }
        ),
    })
}

/// The stretches whose moves away from a road are dropped because the fit of the moved lines broke the track (R53): every stretch
/// that has a `rail_gap` or `rail_kink` (a left-out stretch, a broken join, a turnout it is not tied to, an end that misses its
/// line) in the fit of the moved lines `pushed` but not in the fit of the lines of OpenStreetMap `plain`, or whose worst gap or
/// kink is worse there (by more than [`WORSE_GAP_M`] or [`WORSE_KINK_DEG`]), and the stretches of `stretches` joined to one within
/// `hops` shared nodes.
pub(crate) fn broken_by_pushes(
    plain: &[naves_core::roadplace::RailLine],
    pushed: &[naves_core::roadplace::RailLine],
    stretches: &[naves_core::roadnet::Stretch],
    closure_m: &dyn Fn(Family) -> f64,
    hops: usize,
) -> BTreeSet<String> {
    let before = troubled_joins(plain, closure_m);
    let mut out: BTreeSet<String> = troubled_joins(pushed, closure_m)
        .into_iter()
        .filter(|(id, (gap, kink))| {
            before.get(id).is_none_or(|(was_gap, was_kink)| {
                *gap > was_gap + WORSE_GAP_M || *kink > was_kink + WORSE_KINK_DEG
            })
        })
        .map(|(id, _)| id)
        .filter(|id| stretches.iter().any(|s| &s.id == id))
        .collect();
    for _ in 0..hops {
        let nodes: BTreeSet<i64> = stretches
            .iter()
            .filter(|s| out.contains(&s.id))
            .flat_map(|s| [s.start, s.end])
            .collect();
        let grown: BTreeSet<String> = stretches
            .iter()
            .filter(|s| out.contains(&s.id) || nodes.contains(&s.start) || nodes.contains(&s.end))
            .map(|s| s.id.clone())
            .collect();
        if grown.len() == out.len() {
            break;
        }
        out = grown;
    }
    out
}

/// How many joins away from a stretch the moves broke the moves are dropped at most, step by step, before the moves of its whole
/// line are (R53): the move that breaks it may lie further along the line than its neighbours.
pub(crate) const BROKEN_HOPS_MAX: usize = 4;

/// How far the points of a line pulled aside may lie from the simplified line the fit is given, in metres: the fit follows a
/// line of few points (as OpenStreetMap draws it), not one with a point every few metres.
const PUSHED_SIMPLIFY_M: f64 = 0.05;

/// How much wider, in metres, a gap that both fits have must be with the moves to count as broken by them (R53).
const WORSE_GAP_M: f64 = 0.05;

/// How much more, in degrees, a kink that both fits have must turn with the moves to count as broken by them (R53).
const WORSE_KINK_DEG: f64 = 1.0;

/// The stretches of `lines` with a `rail_gap` or `rail_kink`, each with the worst gap (metres) and kink (degrees) of its joins: a
/// left-out stretch, an unclosed bridge or a turnout it is not tied to counts as an endless gap, an end that misses its line as
/// none.
fn troubled_joins(
    lines: &[naves_core::roadplace::RailLine],
    closure_m: &dyn Fn(Family) -> f64,
) -> BTreeMap<String, (f64, f64)> {
    // the findings of the joins carry the place of the join: the start of the stretch that broke it, or its tie
    let mut at: BTreeMap<(u64, u64), usize> = BTreeMap::new();
    let key = |p: (f64, f64)| (p.0.to_bits(), p.1.to_bits());
    for (i, line) in lines.iter().enumerate() {
        if let Some((p, _)) = line.broken_join {
            at.insert(key(p), i);
        }
        for tie in &line.ties {
            at.insert(key(tie.at), i);
        }
    }
    let worst = |i: usize| {
        let Some(line) = lines.get(i) else {
            return (f64::INFINITY, f64::INFINITY);
        };
        let ties = line.ties.iter().map(|t| t.kink_deg.unwrap_or(0.0));
        let untied = line.ties.iter().any(|t| t.kink_deg.is_none());
        let joined = line.broken_join.map_or((0.0, 0.0), |(_, gap)| {
            (
                gap,
                naves_core::validate::rail_join_turn_deg(lines, i).unwrap_or(0.0),
            )
        });
        (
            if untied { f64::INFINITY } else { joined.0 },
            ties.fold(joined.1, f64::max),
        )
    };
    let mut out: BTreeMap<String, (f64, f64)> = BTreeMap::new();
    for i in naves_core::validate::rail_join_violations(lines, closure_m)
        .iter()
        .filter_map(|v| at.get(&key(v.at)).copied())
    {
        if let Some(line) = lines.get(i) {
            out.insert(line.stretch.clone(), worst(i));
        }
    }
    let _joins_span = tracing::debug_span!("fn.generate.troubled_joins").entered();
    for line in lines {
        let miss = match &line.outcome {
            Err(_) => Some(f64::INFINITY),
            Ok(placed) if placed.bridge.is_some() && !placed.closed => Some(f64::INFINITY),
            // an end that misses its line counts when it is new, not by its size: the next stretch starts where this one ends (a
            // join it breaks is told there), and a moved line is longer than its line, so any move changes the miss at a dead end
            Ok(placed) => closure_miss(&line.stretch, (line.ends_line, line.map_edge_end), placed)
                .map(|_| 0.0),
        };
        if let Some(miss) = miss {
            let entry = out.entry(line.stretch.clone()).or_insert((0.0, 0.0));
            entry.0 = entry.0.max(miss);
        }
    }
    out
}

/// What a railway keeps its distance from: the vehicle roads as the build placed them (after the clean-up), by stretch id, and the
/// test for the water a pushed line must not enter.
struct RailRoads {
    ids: Vec<String>,
    around: naves_core::railclear::Surroundings,
    /// How many of the neighbours of `around` are roads; the platforms follow them, in the order of `platforms`.
    road_count: usize,
    platforms: Vec<PlatformRoom>,
}

/// What the platforms are laid from: the railway points, the platform ways and the features (see [`RailTrack::set_points`]).
type PointSources<'a> = (
    &'a [naves_core::railgraph::RailNode],
    &'a [Vec<(f64, f64)>],
    &'a [Feature],
);

/// How much further than the room the platform check asks a track is moved from a platform, in metres: the smoothing of the move
/// lowers its peak, and the line the fit lays is simplified (within 5 cm) before the fit.
const PLATFORM_PUSH_MARGIN_M: f64 = 0.25;

/// The name a platform has as a neighbour in the tables of the clearance: `platform of <stretch>`.
const PLATFORM_OF: &str = "platform of ";

/// A platform as a neighbour of the tracks other than its own (R54): its own stretch, that stretch's end nodes, and the distance
/// of its middle from the own track.
struct PlatformRoom {
    own: String,
    nodes: [i64; 2],
    offset: f64,
}

impl RailRoads {
    /// No road at all (a build of the rails alone, and the tests).
    fn none() -> RailRoads {
        RailRoads {
            ids: Vec::new(),
            around: naves_core::railclear::Surroundings::default(),
            road_count: 0,
            platforms: Vec::new(),
        }
    }

    /// The roads of `graph` that carry vehicles, bridges and tunnels left out (a bridge is no neighbour: the railway passes under or
    /// over it), and where they cross the railway lines of `rails` (every one, bridges and tunnels too).
    fn from_graph(graph: &RoadGraph, rails: &naves_core::roadnet::Rails, base: &Heightmap) -> Self {
        let degree = road_degrees(graph);
        let roads: Vec<(String, naves_core::railclear::Neighbour)> = graph
            .stretches
            .iter()
            .filter(|s| s.drivable && !s.bridge && !s.tunnel && !s.family.is_rail())
            .map(|s| (s.id.clone(), road_neighbour(s, &degree)))
            .collect();
        let lines: Vec<Vec<(f64, f64)>> =
            rails.stretches.iter().map(|s| s.points.clone()).collect();
        let (ids, roads): (Vec<_>, Vec<_>) = roads.into_iter().unzip();
        RailRoads {
            road_count: ids.len(),
            platforms: Vec::new(),
            ids,
            around: naves_core::railclear::Surroundings::new(
                roads,
                &lines,
                naves_core::railclear::RAIL_ROAD_CLEARANCE_M,
            )
            .with_ground(std::sync::Arc::new(base.clone())),
        }
    }

    /// These roads with the platforms of the railway points `nodes` and the platform ways `platforms` as neighbours (R54): each
    /// laid as the build lays it beside the lines of `rails` (in `graph`, the graph of the roads), before any move, its pieces'
    /// middles its line. The other tracks are moved away from a platform as from a road (see [`place_rails`]).
    fn with_platforms(
        mut self,
        graph: &RoadGraph,
        rails: &naves_core::roadnet::Rails,
        (nodes, platforms, features): PointSources<'_>,
    ) -> Self {
        let mut layout = RailTrack::default();
        layout.set_points(&join_rails(graph, rails), nodes, platforms, features);
        let made = naves_core::rail::point_objects_with(
            &layout.point_lines,
            &layout.points,
            &layout.platforms,
            &|_, _| Some(0.0),
            &|_, _| None,
        );
        // the pieces of one platform follow each other, its first piece first
        let mut lines: Vec<(String, Vec<(f64, f64)>)> = Vec::new();
        for m in made.objects.iter().filter(|m| m.platform_piece) {
            match lines.last_mut() {
                Some((own, line)) if !m.platform && *own == m.object.id.feature => {
                    line.push((m.object.x, m.object.y));
                }
                _ => lines.push((m.object.id.feature.clone(), vec![(m.object.x, m.object.y)])),
            }
        }
        let mut extra = Vec::new();
        for (own, line) in lines {
            let Some(stretch) = rails.stretches.iter().find(|s| s.id == own) else {
                continue;
            };
            let distances: Vec<f64> = line
                .iter()
                .filter_map(|p| naves_core::railclear::distance_to(*p, &stretch.points))
                .collect();
            if line.len() < 2 || distances.is_empty() {
                continue;
            }
            #[expect(
                clippy::cast_precision_loss,
                reason = "a count of platform pieces, far below 2^52"
            )]
            let offset = distances.iter().sum::<f64>() / distances.len() as f64;
            self.ids.push(format!("{PLATFORM_OF}{own}"));
            self.platforms.push(PlatformRoom {
                own,
                nodes: [stretch.start, stretch.end],
                offset,
            });
            extra.push(naves_core::railclear::Neighbour {
                line,
                half_width: naves_core::rail::PLATFORM_HALF_WIDTH_M,
                // a platform crosses nothing (see `Surroundings::including`)
                ends: [false, false],
            });
        }
        if !extra.is_empty() {
            self.around = std::mem::take(&mut self.around).including(extra);
        }
        self
    }

    /// The room the stretch `stretch`, whose bed is `bed` wide, needs from neighbour `index`: a road's; none from its own platform;
    /// from a platform of a track it shares a node with, the platform's own offset (less 5 cm, as [`RailTrack::refresh_points`]
    /// asks), else the half bed and the path beside the platform.
    fn need(
        &self,
        stretch: &naves_core::roadnet::Stretch,
        bed: f64,
        index: usize,
    ) -> naves_core::railclear::Need {
        use naves_core::railclear::Need;
        let Some(platform) = index
            .checked_sub(self.road_count)
            .and_then(|i| self.platforms.get(i))
        else {
            return Need::Road;
        };
        if platform.own == stretch.id {
            Need::Nothing
        } else if platform.nodes.contains(&stretch.start) || platform.nodes.contains(&stretch.end) {
            Need::Fixed(
                platform.offset - naves_core::railclear::PLATFORM_JOINED_SLACK_M
                    + PLATFORM_PUSH_MARGIN_M
                    - naves_core::rail::PLATFORM_HALF_WIDTH_M,
            )
        } else {
            Need::Fixed(
                bed / 2.0 + naves_core::railclear::PLATFORM_CLEAR_M + PLATFORM_PUSH_MARGIN_M,
            )
        }
    }
}

/// Places the track pieces of the railways (rail stage on): every rail stretch of `rails` (the stretches of the final
/// graph) except a trackbed (an abandoned line is only shaped and painted) and a tunnel (its omission is reported by a
/// later stage) is fitted with the pieces of its set, line by line ([`place_rail_lines`]: the stretches of one line join
/// pose to pose), and becomes the objects `rail/<stretch>/<slot>`.
///
/// `road_lines` are the lines of the roads a widened curve must not cut across: the roads of the graph the placement
/// works on, which the corridor step has moved (spec 5.4), and never the lines of OpenStreetMap.
///
/// `fit` is the fit the corridor step took of these very lines (plan Task 12): the track is placed from it and not fitted
/// again. `None` fits the lines as they are drawn; a placement of lines an earlier fit chose and that changed since (a stretch
/// cut into its bridge spans) is [`place_rails_again`].
///
/// A stretch that no set can follow is left out with a `rail_gap` finding; one whose end misses its line by more than the
/// closure (the sums of the straights do not reach it) keeps its pieces and gets a `rail_gap` finding with the miss. A
/// stretch is a trackbed, a spur or industrial when any of its ways is. The track is returned as chains for the height solve
/// ([`RailTrack::chains`]); the objects get their heights from its result ([`RailTrack::levels`]).
#[expect(
    clippy::too_many_arguments,
    reason = "one input per source and switch: the features, the rails, the catalog, the ground's map size and the roads"
)]
fn place_rails(
    features: &[Feature],
    industrial: &BTreeSet<i64>,
    rails: &naves_core::roadnet::Rails,
    strict_nodes: &BTreeSet<i64>,
    catalog: &PieceCatalog,
    map_m: f64,
    road_lines: &[Vec<(f64, f64)>],
    roads: &RailRoads,
    fit: Option<&crate::corridor_stage::RailFit>,
) -> RailTrack {
    place_rails_from(
        features,
        industrial,
        rails,
        strict_nodes,
        catalog,
        map_m,
        (road_lines, roads),
        fit.map_or(TrackFrom::Drawn, TrackFrom::Carried),
    )
}

/// Where the track [`place_rails_from`] places comes from.
#[derive(Clone, Copy)]
enum TrackFrom<'a> {
    /// The lines are fitted, their tight curves widened first.
    Drawn,
    /// The fit the corridor step took of these very lines.
    Carried(&'a crate::corridor_stage::RailFit),
    /// The lines are the ones an earlier fit of this build chose (cut into bridge spans since): they are fitted as they are
    /// and not widened again, and a stretch its chosen line no longer carries falls back to the widenings of its line of
    /// OpenStreetMap ([`naves_core::railwiden::place_widened_rails_with`]). Widening a chosen line again moves the curve, the
    /// track that ends there and every stretch that continues from it, and a stretch whose curve is laid at the tightest arc
    /// of its set can be lost that way (task 16 B3d).
    Chosen,
}

/// [`place_rails`] once more, on lines an earlier fit of this build chose ([`TrackFrom::Chosen`]): after bridge spans were
/// cut into them.
#[expect(
    clippy::too_many_arguments,
    reason = "the inputs of place_rails, without the fit"
)]
fn place_rails_again(
    features: &[Feature],
    industrial: &BTreeSet<i64>,
    rails: &naves_core::roadnet::Rails,
    strict_nodes: &BTreeSet<i64>,
    catalog: &PieceCatalog,
    map_m: f64,
    road_lines: &[Vec<(f64, f64)>],
    roads: &RailRoads,
) -> RailTrack {
    place_rails_from(
        features,
        industrial,
        rails,
        strict_nodes,
        catalog,
        map_m,
        (road_lines, roads),
        TrackFrom::Chosen,
    )
}

/// [`place_rails`] with the track coming from `from`; `around` are the lines of the roads a widened curve must not cut across
/// and the roads the railway keeps its distance from.
#[expect(
    clippy::too_many_lines,
    reason = "one pass over the stretches: pieces, bridges, gaps and findings"
)]
#[expect(
    clippy::too_many_arguments,
    reason = "one input per source and switch: the features, the rails, the catalog, the ground's map size, the roads and where the track comes from"
)]
fn place_rails_from(
    features: &[Feature],
    industrial: &BTreeSet<i64>,
    rails: &naves_core::roadnet::Rails,
    strict_nodes: &BTreeSet<i64>,
    catalog: &PieceCatalog,
    map_m: f64,
    around: (&[Vec<(f64, f64)>], &RailRoads),
    from: TrackFrom<'_>,
) -> RailTrack {
    let (road_lines, roads) = around;
    let _span = tracing::debug_span!("fn.generate.place_rails").entered();
    let mut track = RailTrack::default();
    // (trackbed only, spur, tracks) of each way, from the rail features once
    let mut way_flags: BTreeMap<i64, (bool, bool, u8)> = BTreeMap::new();
    for f in features {
        if let FeatureKind::Rail {
            trackbed_only,
            service,
            tracks,
            ..
        } = &f.kind
        {
            let flags = way_flags.entry(f.way_id).or_insert((false, false, 1));
            flags.0 |= *trackbed_only;
            flags.1 |= service.as_deref() == Some("spur");
            flags.2 = flags.2.max(*tracks);
        }
    }
    // (trackbed only, spur or industrial, tracks) of a stretch: any of its ways
    let tags = |stretch: &naves_core::roadnet::Stretch| -> (bool, bool, u8) {
        let (mut trackbed, mut spur, mut tracks) = (false, false, 1);
        for way in stretch_ways(&stretch.id) {
            let (t, s, n) = way_flags.get(&way).copied().unwrap_or((false, false, 1));
            trackbed |= t;
            spur |= s || industrial.contains(&way);
            tracks = tracks.max(n);
        }
        (trackbed, spur, tracks)
    };
    // tight curves are widened outward to the radius of the set's tightest arc before the fit (ruling R18); the widened
    // line is the line of the stretch from here on: the fit, the bed and the earthwork follow it
    let mut widened = rails.clone();
    // the roads a railway keeps its distance from (R39): the roads as placed, their half widths; the roads never move
    let just_neighbours: Vec<naves_core::railclear::Neighbour> = roads
        .around
        .roads()
        .get(..roads.road_count)
        .unwrap_or_default()
        .to_vec();
    track.neighbours.clone_from(&just_neighbours);
    // the room each line needs, fixed on the line as it was (R51): the moves and the lines the fit makes of it are measured
    // against it. A trackbed, a bridge, a tunnel are not moved and not measured
    let pushable = |stretch: &naves_core::roadnet::Stretch| {
        !(stretch.bridge
            || stretch.tunnel
            || tags(stretch).0
            || !naves_core::catalog::Family::RAILS.contains(&stretch.family))
    };
    // measured on the lines of OpenStreetMap, not on the lines the corridor step fitted and moved: `rails` here are those
    let mut on_osm = rails.clone();
    for stretch in &mut on_osm.stretches {
        if let Some(line) = rails.osm_lines.get(&stretch.id) {
            stretch.points.clone_from(line);
        }
    }
    let targets: BTreeMap<String, naves_core::railclear::Targets> = on_osm
        .stretches
        .iter()
        .filter(|s| pushable(s))
        .map(|s| {
            let bed = if tags(s).2 >= 2 {
                RAIL_BED_DOUBLE_M
            } else {
                RAIL_BED_SINGLE_M
            };
            (
                s.id.clone(),
                roads.around.targets_with(
                    &s.points,
                    bed / 2.0,
                    naves_core::railclear::RAIL_ROAD_CLEARANCE_M,
                    &|i| roads.need(s, bed, i),
                ),
            )
        })
        .collect();
    track.clearance_before = clearance_table(&on_osm, &roads.around, &roads.ids, &targets);
    // the fit of the corridor step (plan Task 12): it fitted the track plainly before it moved anything, so the lines of `rails`
    // are the lines that fit chose and the track is placed from it here. Without it (a placement after bridge spans were cut into
    // the lines, a project without the corridor step) the track is fitted now
    let chosen = matches!(from, TrackFrom::Chosen);
    let (stretches, mut lines, widening) = if let TrackFrom::Carried(fit) = from {
        (fit.stretches.clone(), fit.lines.clone(), fit.widening)
    } else {
        let _fit_span = tracing::debug_span!("fn.generate.rail_fit_round").entered();
        let alternatives = if chosen {
            fallback_lines(rails, &|s| tags(s).0)
        } else {
            BTreeMap::new()
        };
        place_widened_rails_with(
            catalog,
            &rails.stretches,
            &alternatives,
            &|s| tags(s).1,
            &|s| chosen || tags(s).0,
            &|s| s.tunnel || tags(s).0,
            strict_nodes,
            road_lines,
            // a single fit: nothing of an earlier fit of the track is here to be widened again
            &mut WidenCache::new(),
        )
    };
    widened.stretches = stretches;
    for stretch in &mut widened.stretches {
        stretch.path = tags(stretch).0;
    }
    // the lines the widening moved keep their OpenStreetMap line: a crossing only the moved line makes is none
    for stretch in &widened.stretches {
        if let Some(osm) = rails.stretches.iter().find(|s| s.id == stretch.id)
            && osm.points != stretch.points
        {
            // a line placed again (after bridge spans were cut into it) keeps the line it had at first
            widened
                .osm_lines
                .entry(stretch.id.clone())
                .or_insert_with(|| osm.points.clone());
        }
    }
    track.widened_curves = widening.curves;
    track.widen_unreached = widening.unreached;
    track.widen_max_move_m = widening.max_move_m;
    // the widened lines are the rails from here on, for every later stage (see `RailTrack::rails`)
    track.rails = widened.clone();
    track.clearance = clearance_after(&widened, roads, &targets);
    let rails = &widened;
    // no piece is placed outside the map: a chain of bridge models that covers its line may reach past the cut at the
    // map's edge
    let (edge_found, clipped) = clip_to_map(&mut lines, map_m, &rails.stretches);
    track.violations.extend(edge_found);
    track.chains = rail_chains(&lines);
    track.branch_ties = turnout_ties(&lines);
    add_beds(&mut track, rails, &tags);
    track.violations.extend(trackbed_bridge_gaps(rails, &tags));
    track
        .violations
        .extend(rail_tunnel_violations(&rails.stretches));
    // the joins the fit could not make pose to pose: a gap above the closure of the standard set, a kink by its heading
    track
        .violations
        .extend(rail_join_violations(&lines, &|family| {
            FitRules::for_family(catalog, family).end_closure_m
        }));
    track.violations.extend(rail_switch_violations(&lines));
    let lengths: BTreeMap<&str, f64> = rails
        .stretches
        .iter()
        .map(|s| (s.id.as_str(), polyline_length_m(&s.points)))
        .collect();
    // the dead ends of the railway lines (a node that only one rail stretch reaches): a run of pieces on a road there is left out
    // whatever its length (R65)
    let mut rail_degree: BTreeMap<i64, usize> = BTreeMap::new();
    for s in &rails.stretches {
        *rail_degree.entry(s.start).or_default() += 1;
        *rail_degree.entry(s.end).or_default() += 1;
    }
    let dead_ends: Vec<(f64, f64)> = rails
        .stretches
        .iter()
        .flat_map(|s| {
            [(s.start, s.points.first()), (s.end, s.points.last())]
                .into_iter()
                .filter(|(node, _)| rail_degree.get(node) == Some(&1))
                .filter_map(|(_, p)| p.copied())
        })
        .collect();
    // the ends of the rail bridges: a piece next to one is never on a road (R65)
    let bridge_ends: Vec<(f64, f64)> = rails
        .stretches
        .iter()
        .filter(|s| s.bridge)
        .flat_map(|s| s.points.first().into_iter().chain(s.points.last()).copied())
        .collect();
    let _collect_span = tracing::debug_span!("fn.generate.rail_collect").entered();
    for line in lines {
        match line.outcome {
            Ok(placed) => {
                // only a stretch that carries pieces counts: not one that was left out or clipped to nothing
                if !placed.pieces.is_empty() {
                    track
                        .sets
                        .insert(line.stretch.clone(), placed.set == Family::RailSmall);
                    track.piece_count += placed.pieces.len();
                    track.track_m += lengths.get(line.stretch.as_str()).copied().unwrap_or(0.0);
                    if placed.bridge.is_some() {
                        track.bridge_count += 1;
                    }
                }
                // a bridge that does not cover its line is told whether it ends the line or not (the next track starts at
                // its end, but the stretch before the gap between them is not on the ground)
                if clipped.contains(&line.stretch) {
                    // the edge of the map is told already
                } else if let Some(choice) = placed.bridge.filter(|_| !placed.closed) {
                    track.violations.push(Violation {
                        rule: Rule::RailGap,
                        at: (placed.end.x, placed.end.y),
                        message: format!(
                            "railway bridge {} falls short of its line: {}; the bridge is kept",
                            line.stretch,
                            choice.describe()
                        ),
                    });
                } else if let Some(found) =
                    closure_miss(&line.stretch, (line.ends_line, line.map_edge_end), &placed)
                {
                    track.violations.push(found);
                }
                // no piece of track on a road's surface outside a level crossing (R63, R65): such a piece is left out and told
                let on_road = if placed.bridge.is_some() {
                    Vec::new()
                } else {
                    rails
                        .stretches
                        .iter()
                        .find(|s| s.id == line.stretch)
                        .map_or_else(Vec::new, |s| {
                            pieces_on_road(&placed.pieces, &s.points, roads, &bridge_ends)
                        })
                };
                // only short runs and runs at a dead end of the line are left out; a longer run is kept (R65)
                let runs: Vec<OnRoadRun> = on_road_runs(&placed.pieces, &on_road, &dead_ends)
                    .into_iter()
                    .map(|run| OnRoadRun {
                        stretch: line.stretch.clone(),
                        road_name: roads.ids.get(run.road).cloned().unwrap_or_default(),
                        ..run
                    })
                    .collect();
                let mut on_road = vec![None; placed.pieces.len()];
                for run in runs.iter().filter(|r| r.left_out) {
                    for k in run.first..=run.last {
                        if let Some(slot) = on_road.get_mut(k) {
                            *slot = Some(run.road);
                        }
                    }
                }
                track.on_road_runs.extend(runs);
                // what the track has is what is made
                track.piece_count -= on_road
                    .iter()
                    .filter(|r| r.is_some())
                    .count()
                    .min(track.piece_count);
                for (k, piece) in placed.pieces.iter().enumerate() {
                    let Ok(slot) = u32::try_from(k) else {
                        break;
                    };
                    let id = ObjectId {
                        feature: line.stretch.clone(),
                        preset: "rail".to_string(),
                        slot,
                    };
                    let turned = (piece.origin.heading - piece.start.heading).cos() < 0.0;
                    let object = GeneratedObject {
                        id: id.clone(),
                        model: piece.model.clone(),
                        x: piece.origin.x,
                        y: piece.origin.y,
                        yaw: piece.origin.heading,
                        scale: 1.0,
                    };
                    if let Some(road) = on_road.get(k).copied().flatten() {
                        track.on_road.insert((line.stretch.clone(), slot));
                        track.left_out.insert(
                            (line.stretch.clone(), slot),
                            LeftOutPiece {
                                object,
                                turned,
                                road: roads.ids.get(road).cloned().unwrap_or_default(),
                                samples: vec![
                                    (piece.start.x, piece.start.y),
                                    (piece.origin.x, piece.origin.y),
                                    (piece.end.x, piece.end.y),
                                ],
                            },
                        );
                        continue;
                    }
                    let deck = placed
                        .bridge
                        .and(
                            catalog
                                .rail(placed.set)
                                .iter()
                                .find(|p| p.model == piece.model),
                        )
                        .and_then(naves_core::rail::bridge_deck_y);
                    if let Some(deck) = deck {
                        track.deck_offsets.insert(id.clone(), deck);
                    }
                    // a piece that lies turned round (the far end of a bridge, a curve piece laid the other way up
                    // the line): its model's front points against the travel
                    if turned {
                        track.turned.insert(id);
                    }
                    track.objects.push(object);
                }
            }
            Err(left_out) if left_out.bridge => track.violations.push(Violation {
                rule: Rule::RailBridgeNotBuilt,
                at: left_out.at,
                message: format!(
                    "railway bridge {} is not built: {}",
                    line.stretch, left_out.reason
                ),
            }),
            Err(left_out) => track.violations.push(Violation {
                rule: Rule::RailGap,
                at: left_out.at,
                message: format!(
                    "railway stretch {} is left out, no track set follows it: {}",
                    line.stretch, left_out.reason
                ),
            }),
        }
    }
    track
}

/// The water of a build as the stage made it: the plan (the network on the lines the corridor step made, the levels and
/// the findings) and the beds it dug into the ground.
///
/// It is what the shaping reads: [`Dug::ground`] is the terrain the roads and the rails are laid on (the beds where they
/// were dug, else the original ground), and [`Dug::water`] the vertices of the beds, which keep their height and are the
/// water's findings and not the user's (water plan Task 5, rulings F14 and I1).
struct Dug {
    /// The water of the map; `None` with the water stage off.
    plan: Option<WaterPlan>,
    /// What the carve made of it; `None` with the water stage off.
    carved: Option<naves_core::water::beds::Carved>,
}

impl Dug {
    /// The beds of `plan` dug into `base`, with what the carve found added to the plan's findings.
    ///
    /// `built` are the strips of the roads and tracks as built and `lots` the lots: the water leaves them the ground they
    /// stand on, with a terrain cell on either side.
    fn dig(
        plan: Option<WaterPlan>,
        base: &Heightmap,
        (built, lots): (&[RoadStrip], &[AreaPatch]),
        progress: &dyn Fn(&str),
    ) -> Dug {
        let carved = plan.as_ref().map(|plan| {
            let _span = tracing::debug_span!("stage.water_beds").entered();
            let started = std::time::Instant::now();
            let kept = naves_core::conform::footprint(base, built, lots, f64::from(base.cell_m));
            let (carved, findings) = naves_core::water::beds::carve_beside(
                base,
                &plan.network,
                &plan.levels,
                &plan.spans,
                plan.lake_depth_m,
                &plan.planes,
                &kept,
            );
            progress(&format!(
                "Water beds: {} strips, {:.0} m3 cut, {:.0} m3 fill, {} deep cuts, the deepest {:.1} m ({:.2} s)",
                carved.strips.len(),
                carved.cut_m3,
                carved.fill_m3,
                carved.deep_cuts,
                carved.deepest_cut_m,
                started.elapsed().as_secs_f64()
            ));
            (carved, findings)
        });
        let (carved, findings) = match carved {
            Some((carved, findings)) => (Some(carved), findings),
            None => (None, Vec::new()),
        };
        let mut plan = plan;
        if let Some(plan) = plan.as_mut() {
            plan.findings.extend(findings);
            plan.beds = carved.as_ref().map(|carved| BedFigures {
                moved: carved.moved.clone(),
                deep_cuts: carved.deep_cuts,
                deep_cut_waters: carved.deep_cut_waters,
                deepest: carved.deepest.clone(),
            });
        }
        Dug { plan, carved }
    }

    /// The ground the roads and the rails are laid on: the beds where they were dug, else `base`.
    fn ground<'a>(&'a self, base: &'a Heightmap) -> &'a Heightmap {
        self.carved
            .as_ref()
            .map_or(base, |carved| &carved.heightmap)
    }

    /// The vertices the water holds, or nothing with the stage off.
    fn water(&self) -> &[bool] {
        self.carved.as_ref().map_or(&[], |carved| &carved.held)
    }

    /// The water of the map the height solves and the ties read.
    fn at(&self) -> Option<naves_core::water::beds::Water<'_>> {
        self.plan.as_ref().map(WaterPlan::water)
    }
}

#[expect(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "one input per source and switch; the steps read in the order the build takes them"
)]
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
    rail_max_grade: f64,
    lake_depth_m: f64,
    stop: &Stop,
    progress: &dyn Fn(&str),
) -> Result<Roads, BuildError> {
    let features = &read.features;
    // the water of the map is read before the corridor step (water plan Task 5, ruling 8), which moves the roads beside
    // it: the network is the build's, the levels come after the step
    let mut water_in = stages
        .water
        .then(|| water_in_reading(read, base, lake_depth_m, progress))
        .flatten();
    stop.check()?;
    // the fits of this build are kept for the next one, in the user's cache folder
    let fits = crate::fitcache::store(tools.durable_cache_dir(), stages.cache, &|key| {
        std::env::var_os(key)
    });
    let has_roads = features
        .iter()
        .any(|f| matches!(f.kind, FeatureKind::Road { .. }));
    // a map without roads runs no corridor step, so nothing moves a line and the water is solved and dug before the
    // branch below: a map of water only, of rails and water, or of lots and water gets its beds and its findings too
    // (review finding I8). With roads the water comes out of the placement, once the corridor step has run
    // the water's pieces are read off the same catalog the roads take, and a map of water only, of water and rails or of
    // water and lots has no road stage to read it: without it the water would have no model to lay (water plan Task 6,
    // item 2), and the plan of the lake planes would not know whether the catalog holds a plane (fix round 1)
    // a map with no water in it needs no catalog, and so no game
    let has_water = !(read.water_features.is_empty() && read.water_areas.is_empty());
    let no_roads_catalog = if !has_roads && stages.water && has_water {
        progress("Reading the road pieces of the game");
        Some(catalog_with_fits(
            road_catalog(tools, &tools.cache_dir)?,
            fits.as_ref(),
        ))
    } else {
        None
    };
    let mut no_roads_water = match (has_roads, no_roads_catalog.as_ref()) {
        (false, Some(catalog)) => water_in.take().map(|input| {
            let network = input.network.clone();
            water_plan(input, (&network, network.clone()), base, catalog, progress)
        }),
        _ => None,
    };
    // a railway crosses the water of a map without roads too (water plan Task 7): the crossings, the bridges the rivers
    // ask for, the track placed with them and what the water loses
    let mut alone: Option<RailsAlone> = None;
    if !has_roads {
        let crossed = if stages.rail {
            split_rails(&build_graph(features)).1
        } else {
            naves_core::roadnet::Rails::default()
        };
        let roads = RoadGraph::default();
        let cell_m = f64::from(base.cell_m);
        if stages.rail
            && let Some(plan) = no_roads_water.as_mut()
        {
            cross_water(plan, &roads, &crossed, features, cell_m);
        }
        let added = no_roads_water
            .as_ref()
            .zip(no_roads_catalog.as_ref())
            .map_or_else(Default::default, |(plan, catalog)| {
                naves_core::water::bridges::added_bridges(
                    &plan.crossings,
                    &plan.network,
                    &crossed,
                    catalog,
                )
            });
        if stages.rail {
            // a project with railways and no road: there is no road stage to run, the rails are the ones the graph
            // holds; they are solved alone
            let mut cut = crossed.clone();
            if let Some(catalog) = no_roads_catalog.as_ref() {
                let spans = naves_core::water::bridges::join_rail_spans(
                    &added.rails,
                    Vec::new(),
                    &crossed,
                    catalog,
                );
                cut = naves_core::roadnet::rails_with_bridge_spans(&crossed, &spans);
            }
            alone = Some(rails_alone(
                read,
                &cut,
                base,
                frame,
                rail_max_grade,
                tools,
                fits.as_ref(),
                progress,
            )?);
        }
        if let Some(plan) = no_roads_water.as_mut() {
            let track = alone.as_ref().and_then(|alone| alone.0.as_ref());
            take_spans(
                plan,
                &roads,
                &crossed,
                &built_decks(&[], track),
                &[],
                &added.refused,
                features,
                cell_m,
                progress,
            );
        }
    }
    let tracks_alone = alone
        .as_ref()
        .and_then(|(track, ..)| track.as_ref())
        .map(|track| track.bed_strips(&track.strips, true))
        .unwrap_or_default();
    if let (Some(water), Some(catalog)) = (no_roads_water.as_mut(), no_roads_catalog.as_ref()) {
        let track = alone.as_ref().and_then(|alone| alone.0.as_ref());
        let decks = track.map_or_else(Vec::new, |track| {
            let bridges = (&RoadGraph::default(), &track.rails);
            decks_over(water, bridges, (&[], &[]), Some(track), catalog)
        });
        lower_under_roads(water, &tracks_alone, &[], &decks, base, catalog, progress);
    }
    let dug = Dug::dig(no_roads_water, base, (&tracks_alone, &[]), progress);
    if !has_roads {
        let under = dug
            .at()
            .zip(no_roads_catalog.as_ref())
            .zip(alone.as_ref().and_then(|alone| alone.0.as_ref()))
            .map(|((water, catalog), track)| {
                let graph = RoadGraph::default();
                let decks = water_under_decks(&graph, &track.rails, &water, catalog);
                let mut found = water_clearance_findings(&decks, &[], &[], Some(track));
                found.extend(unknown_deck_findings(&graph, &track.rails, &water, catalog));
                found
            });
        let (rail_track, profiles, fit_memo) =
            alone.unwrap_or_else(|| (None, Profiles::default(), (0, 0, 0)));
        trim_fits(fits.as_ref());
        // the stage is on: the lots (or their absence) are reported like any other build, never as "off"
        let roads = if stages.lots {
            // the lots' ground is shaped on the ground the water dug, as the rails and the roads are
            lots_only(
                lots,
                features,
                lakes,
                dug.ground(base),
                held,
                dug.water(),
                frame,
                progress,
            )?
        } else {
            empty_roads()
        };
        let mut roads = Roads {
            profiles,
            fit_memo,
            rail_track,
            ..roads
        };
        // the rails are the only thing to shape the terrain to (on the lots' ground, where there are lots)
        let beds = roads
            .rail_track
            .as_ref()
            .map(|track| track.bed_strips(&track.strips, true))
            .unwrap_or_default();
        if !beds.is_empty() {
            // the lots' ground and the beds are shaped together from the ground the water dug, as the joint solve does
            let lot_patches = roads
                .net
                .lots
                .as_ref()
                .map_or_else(Vec::new, |report| area_patches(&report.surfaces));
            roads.conformed = Some(conform_held(
                dug.ground(base),
                &beds,
                &[],
                &lot_patches,
                &[],
                held,
                dug.water(),
            )?);
        }
        if roads.catalog.is_none() {
            roads.catalog = no_roads_catalog;
        }
        roads.water = dug.plan;
        if let Some(plan) = roads.water.as_mut() {
            plan.findings.extend(under.into_iter().flatten());
            build_over_water(plan, &tracks_alone, &[], base);
        }
        return Ok(roads);
    }
    progress("Reading the road pieces of the game");
    let catalog = {
        let _span = tracing::debug_span!("stage.road_catalog").entered();
        let catalog = catalog_with_fits(road_catalog(tools, &tools.cache_dir)?, fits.as_ref());
        if stages.street_pieces == StreetPieces::GreyBrownSideArms {
            catalog.with_brown_side_arms()
        } else {
            catalog
        }
    };
    progress("Placing the roads");
    let areas = water_areas(lakes, frame);
    let plan = {
        let _span = tracing::debug_span!("stage.place_roads").entered();
        plan_roads_from(
            features,
            &read.changes,
            &catalog,
            base,
            &read.water,
            &read.bridge_water,
            lakes,
            frame,
            stages,
            lots,
            stages.rail.then_some(RailOptions {
                industrial: &read.rail_industrial,
                max_grade: rail_max_grade,
                nodes: &read.rail_nodes,
                platforms: &read.rail_platforms,
                areas: &areas,
            }),
            water_in,
            netclean::Switches::DEFAULT,
            stop,
            progress,
        )?
    };
    stop.check()?;
    progress("Shaping the terrain to the roads");
    let Placed {
        net,
        junctions,
        profiles,
        ..
    } = plan.placed;
    let banks = plan.banks;
    let mut rail_track = plan.rail_track;
    // the beds the water digs (water plan Task 5, ruling 8's last step): every reach and every lake is dug into the
    // original ground, and the ground the beds set is held against the roads and the railways, which are shaped on top of
    // it in this order: water, then rails, then roads (design 5.7, ruling F14)
    // the lots' smooth ground is a polygon patch beside the discs of the junctions
    let lot_patches = net
        .lots
        .as_ref()
        .map_or_else(Vec::new, |report| area_patches(&report.surfaces));
    let built: Vec<RoadStrip> = profiles
        .strips
        .iter()
        .cloned()
        .chain(
            rail_track
                .iter()
                .flat_map(|track| track.bed_strips(&track.strips, true)),
        )
        .collect();
    let mut plan_water = plan.water;
    if let Some(water) = plan_water.as_mut() {
        let decks = decks_over(
            water,
            (&plan.graph, &plan.rails),
            (&net.roads, &profiles.strips),
            rail_track.as_ref(),
            &catalog,
        );
        lower_under_roads(
            water,
            &built,
            &lot_patches,
            &decks,
            base,
            &catalog,
            progress,
        );
    }
    let dug = Dug::dig(plan_water, base, (&built, &lot_patches), progress);
    // what the height solves hold: the hand's vertices and the beds', and the beds apart from them
    let held_beds: Vec<bool> = if dug.water().is_empty() {
        Vec::new()
    } else {
        held.iter()
            .zip(dug.water())
            .map(|(shaped, bed)| *shaped || *bed)
            .collect()
    };
    let held_any: &[bool] = if held_beds.is_empty() {
        held
    } else {
        &held_beds
    };
    let beds_ground: &Heightmap = dug.ground(base);
    let beds_water: &[bool] = dug.water();
    // the beds apart from the hand's ground: where both hold a vertex the hand's stays (ruling I1)
    let beds_only: Vec<bool> = if held.is_empty() {
        beds_water.to_vec()
    } else {
        held.iter()
            .zip(beds_water)
            .map(|(shaped, bed)| *bed && !*shaped)
            .collect()
    };
    let water_at = dug.at();
    let fords: &[naves_core::water::crossings::FordZone] =
        dug.plan.as_ref().map_or(&[], |plan| &plan.fords);
    let patches = level_patches(&junctions, f64::from(base.cell_m));
    // the ground under every placed deck is shaped for it, from the deck as placed
    let spans = bridge_spans(&net, &profiles.strips, &catalog, &plan.graph);
    stop.check()?;
    let (conformed, profiles, grid_findings) = match height_solve {
        HeightSolve::Joints => {
            let _span = tracing::debug_span!("stage.conform").entered();
            (
                conform_held(
                    beds_ground,
                    &{
                        // the roads' strips, then the rails' beds (which rank above every road); the bridges refer to the
                        // roads' strips by index, so the beds come last
                        let mut strips = earthwork_strips(&profiles.strips, &net, &plan.graph);
                        if let Some(track) = rail_track.as_ref() {
                            strips.extend(track.bed_strips(&track.strips, true));
                            // and the ground between a bed and a road beside it: one slope from the one to the other
                            strips.extend(track.earthwork_between(&profiles.strips));
                        }
                        strips
                    },
                    &patches,
                    &lot_patches,
                    &spans,
                    held,
                    beds_water,
                )?,
                profiles,
                Vec::new(),
            )
        }
        HeightSolve::Grid => {
            let _span = tracing::debug_span!("stage.conform").entered();
            // the rails are solved in the same program as the roads
            // the solve is given the rails' whole strips (grade and grade-change rows run along the line, over a change of
            // width) and chains whose pieces carry their bed width (double track 10.5 m), which the footprint, the
            // bank and the across rows read per segment
            let sized = rail_track.as_ref().map(RailTrack::sized_chains);
            // with rails the bridges over a rail keep their clearance in the solve too
            let grid_graph = if rail_track.is_some() {
                join_rails(&plan.graph, &plan.rails)
            } else {
                plan.graph.clone()
            };
            let grid_ties = rail_track.as_ref().map(RailTrack::grid_ties);
            let rails = rail_track
                .as_ref()
                .zip(sized.as_deref())
                .zip(grid_ties.as_deref())
                .map(|((track, chains), ties)| {
                    (chains, track.strips.as_slice(), rail_max_grade, ties)
                });
            let (conformed, profiles, findings, rail_strips, size) = solved_grid(
                base,
                &net,
                &grid_graph,
                &profiles,
                &junctions,
                &lot_patches,
                &spans,
                &catalog,
                held_any,
                rails,
                &banks,
                // the water's own rule: no ground of a road's footprint lies below the surface of the water there
                // (ruling F9, the same levels the beds and the water ties read)
                // a ford's road goes under the surface on purpose
                &|x, y| {
                    if fords.iter().any(|ford| ford.holds((x, y))) {
                        None
                    } else {
                        water_level_at(water_at.as_ref(), x, y)
                    }
                },
                // the ground the game gets and the vertices the water holds (the hand's win a vertex they share with a
                // bed, ruling I1), so the beds are not filled again
                Some((beds_ground, &beds_only)),
                &water_at.as_ref().map_or_else(Vec::new, |water| {
                    water_under_decks(&plan.graph, &plan.rails, water, &catalog)
                }),
            )?;
            // the water's clearance and the water that stands on a road are measured on the result, for both height solves
            // alike
            let findings: Vec<_> = findings
                .into_iter()
                .filter(|f| !matches!(f.rule, Rule::WaterClearance | Rule::RoadInWater))
                .collect();
            progress(&format!(
                "Grid height solve: {} after {} iterations, {} unknowns, {:.1} s",
                if size.almost_solved {
                    "AlmostSolved"
                } else {
                    "Solved"
                },
                size.iterations,
                size.unknowns,
                size.seconds
            ));
            let (mut conformed, mut profiles) = (conformed, profiles);
            if let Some(track) = rail_track.as_mut() {
                track.solved(rail_strips);
                let told: Vec<(f64, f64)> = findings
                    .iter()
                    .filter(|f| f.rule == Rule::RailGrade)
                    .map(|f| f.at)
                    .collect();
                track.check_grades(rail_max_grade, &told);
                // the road rises to the top of each crossing block, and the ground around the crossings is shaped to it again
                let (humped, ground) = track.crossing_humps(&net, &profiles.strips);
                if !ground.is_empty() {
                    conformed.heightmap =
                        conform_held(&conformed.heightmap, &ground, &[], &[], &[], held_any, &[])?
                            .heightmap;
                }
                // and the ground between a bed and a road beside it is one slope from the one to the other; nothing else is
                // shaped again (the solve's road keeps its cross fall)
                let between = track.earthwork_between(&humped);
                if !between.is_empty() {
                    // the beds among the vertices that keep their height, not the hand's ground alone: the slope must not
                    // fill a bed the water dug (water plan Task 5, ruling I4)
                    let only = naves_core::conform::held_but_under(
                        &conformed.heightmap,
                        &between,
                        held_any,
                    );
                    conformed.heightmap =
                        conform_held(&conformed.heightmap, &between, &[], &[], &[], &only, &[])?
                            .heightmap;
                }
                // (the ties were read again on the grid's heights there, so the findings and the blocks follow them)
                profiles.strips = humped;
            }
            (conformed, profiles, findings)
        }
    };
    // the beds go up to the decks: the road at the end of a bridge gets its ground back. Without water the ground stays as it is
    let mut conformed = conformed;
    if dug.plan.is_some() {
        let raised = naves_core::bridge_ends::close_ends(
            &mut conformed.heightmap,
            &profiles.strips,
            &spans,
            held,
        );
        progress(&format!(
            "Ground raised under the ends of the bridges: {} vertices",
            raised.len()
        ));
    }
    let mut opened = naves_core::water::openings::Opened::default();
    if let Some(water) = dug.plan.as_ref() {
        opened = open_rivers(
            water,
            (&profiles.strips, rail_track.as_ref(), &lot_patches),
            (&spans, naves_core::bridgekind::panel_slab(&catalog)),
            held,
            &mut conformed.heightmap,
            progress,
        );
    }
    // every bridge over water, measured on the heights the build ends up with (water plan Task 7)
    let under = water_at.as_ref().map(|water| {
        let decks = water_under_decks(&plan.graph, &plan.rails, water, &catalog);
        let mut found =
            water_clearance_findings(&decks, &net.roads, &profiles.strips, rail_track.as_ref());
        found.extend(unknown_deck_findings(
            &plan.graph,
            &plan.rails,
            water,
            &catalog,
        ));
        found
    });
    let fit_memo = catalog.fits().counts();
    trim_fits(fits.as_ref());
    // the ring of a bank the water does not hold: where a track shaped it under the water's surface it is the water's
    // finding
    let mut water = dug.plan;
    if let (Some(plan), Some(carved)) = (water.as_mut(), dug.carved.as_ref()) {
        let rails = rail_track.as_ref().map_or(&[][..], |track| &track.strips);
        plan.findings.extend(ring_findings(
            carved,
            &conformed.heightmap,
            rails,
            &opened.dug,
        ));
    }
    if let Some(plan) = water.as_mut() {
        plan.findings.extend(under.into_iter().flatten());
        let mut strips = profiles.strips.clone();
        if let Some(track) = rail_track.as_ref() {
            strips.extend(track.bed_strips(&track.strips, true));
        }
        build_over_water(plan, &strips, &lot_patches, base);
        if let Some(track) = rail_track.as_ref() {
            let tracks = tracks_per_stretch(features);
            let beside = rail_beside_water_findings(track, plan, &catalog, &tracks);
            plan.findings.extend(beside);
        }
    }
    Ok(Roads {
        rail_track,
        net,
        graph: plan.graph,
        profiles,
        junctions,
        conformed: Some(conformed),
        catalog: Some(catalog),
        fit_memo,
        dips: plan.dips,
        grid_findings,
        corridor: plan.corridor,
        water,
        aprons: opened.aprons,
        under_aprons: opened.carried,
    })
}

/// The distance from `p` to the closed segment `a`–`b`, in metres.
fn distance_to_segment(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 0.0 {
        (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (p.0 - (a.0 + t * dx)).hypot(p.1 - (a.1 + t * dy))
}

/// How far under the water's surface the ground of a bank's ring may end before it is told, in metres.
const RING_UNDER_M: f64 = 0.05;

/// The lowest place of a 50 m square: how far under, where, the ground now and the surface.
type Lowest = (f64, (f64, f64), f64, f64);

/// The findings of the ring of the banks (the crest beyond the channel's own top width, which the water does not hold):
/// where the final ground `ground` ends more than [`RING_UNDER_M`] under the surface the bank keeps in, and lower than what
/// the carve made of it, and a railway of `rails` lies by it, the track shaped it so, and the water stands out of its bank
/// there. Where the carve itself left it under the surface, and the track raised it or left it be, the track is not the
/// reason and there is no finding, nor is there one where a river is `led_through` the ground. One `rail_in_water` per 50 m square, at the lowest place. A road is told where water
/// lies on it ([`wet_findings`]).
fn ring_findings(
    carved: &naves_core::water::beds::Carved,
    ground: &Heightmap,
    rails: &[RoadStrip],
    led_through: &BTreeSet<usize>,
) -> Vec<Violation> {
    let size = usize::try_from(ground.size).unwrap_or(0);
    let cell = f64::from(ground.cell_m);
    if size == 0 {
        return Vec::new();
    }
    // the lowest place of every 50 m square: how far under the surface, where, and the surface there
    let mut squares: BTreeMap<(i64, i64), Lowest> = BTreeMap::new();
    for &(vertex, surface) in &carved.ring {
        if led_through.contains(&vertex) {
            continue;
        }
        let (Some(&now), Some(&dug)) = (ground.h.get(vertex), carved.heightmap.h.get(vertex))
        else {
            continue;
        };
        let (now, dug) = (f64::from(now), f64::from(dug));
        let under = surface - now;
        // only where the road or the track lowered the ground: where the carve left it under the surface and the road raised
        // it, or left it be, the road did not make the bank low (review finding M4)
        if under <= RING_UNDER_M || now >= dug - naves_core::water::beds::HELD_TOL_M {
            continue;
        }
        let (col, row) = (vertex % size, vertex / size);
        #[expect(
            clippy::cast_precision_loss,
            reason = "a column and a row of a grid far below 2^53"
        )]
        let at = (col as f64 * cell, row as f64 * cell);
        #[expect(
            clippy::cast_possible_truncation,
            reason = "a square number of a map position"
        )]
        let square = ((at.0 / 50.0).floor() as i64, (at.1 / 50.0).floor() as i64);
        let worst = squares.entry(square).or_insert((under, at, surface, now));
        if under > worst.0 {
            *worst = (under, at, surface, now);
        }
    }
    squares
        .into_values()
        .filter(|&(_, at, _, _)| {
            rails.iter().any(|strip| {
                strip.joints.windows(2).any(|pair| match pair {
                    [a, b] => {
                        distance_to_segment(at, (a.0, a.1), (b.0, b.1))
                            <= strip.half_width + 2.0 * cell
                    }
                    _ => false,
                })
            })
        })
        .map(|(under, at, surface, now)| Violation {
            rule: Rule::RailInWater,
            at,
            message: format!(
                "The ground beside the water ends at {now:.2} m here, {under:.2} m under its surface ({surface:.2} m): a railway shaped the bank, which the water does not hold"
            ),
        })
        .collect()
}

/// The rails of a grid solve: their chains of pieces, the strips of the joint solve and the steepest grade.
type RailsSolved<'a> = (&'a [Vec<PlacedRoad>], &'a [RoadStrip], f64, &'a [LevelTie]);

/// What [`solved_grid`] returns: the conformed ground, the profiles, the findings, the rails' strips and the size of the solve.
type GridSolved = (
    Conformed,
    Profiles,
    Vec<Violation>,
    Vec<RoadStrip>,
    naves_core::gridsolve::SolveSize,
);

/// The terrain shaped to the roads by the grid height solve (`[roads] height_solve = "grid"`): the lots' ground
/// shaped first, then the heights of the terrain vertices around the roads solved as one problem, so that the result
/// is the terrain the game gets (see [`naves_core::gridsolve`]).
///
/// Beside the terrain come the roads as the solved terrain carries them, with the same joints and the heights the game
/// reads there ([`naves_core::gridsolve::GridSolved::profiles`]), so that the objects stand on the terrain that was
/// built, and the findings of the solve: one per rule and 50 m square, for the build's violations. A bridge over a
/// road keeps its clearance in the solve with the deck's thickness from the catalog.
///
/// With `beds` the solve reads the original ground and the ground of the build is the dug one: the vertices the corridor
/// shapes carry the solve's heights, and every other vertex that the carve changed carries the dug ground, so a cutting
/// or a bank away from the roads is not undone (water plan Task 5, rulings I4 and N1).
///
/// # Errors
/// [`BuildError::Conform`] when the lots' ground cannot be shaped, [`BuildError::GridSolve`] when the solve cannot be
/// worked on or has no solution.
#[expect(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "one input per part of the network, and the steps read in the order the solve takes them"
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
    rails: Option<RailsSolved<'_>>,
    banks: &[naves_core::corridor::BankTie],
    water_level: &dyn Fn(f64, f64) -> Option<f64>,
    beds: Option<(&Heightmap, &[bool])>,
    water_decks: &[naves_core::water::bridges::WaterUnderDeck],
) -> Result<GridSolved, BuildError> {
    let _span = tracing::debug_span!("stage.grid_solve").entered();
    // the solve is given the original ground, with the beds among the vertices that keep their height (ruling I4): the
    // roads and the rails take their heights from the terrain they lie on, not from the dug beds
    let lot_shaped = conform_held(
        base,
        &[],
        &[],
        lot_patches,
        &[],
        held,
        beds.map_or(&[], |(_, water)| water),
    )?;
    // the rails' track after the roads' pieces, and their strips after the roads' strips: one solve
    let roads = net.roads.len();
    // the branches of the turnouts are tied to their turnouts' height, as the joint solve ties them
    let ties: &[LevelTie] = rails.map_or(&[], |(_, _, _, ties)| ties);
    let (joint, strips): (std::borrow::Cow<'_, PlacedNetwork>, Vec<RoadStrip>) = match rails {
        Some((chains, rail_strips, max_grade, _)) if !rail_strips.is_empty() => {
            let strips = profiles
                .strips
                .iter()
                .cloned()
                .chain(rail_strips.iter().map(|strip| RoadStrip {
                    slots: strip.slots.iter().map(|slot| slot + roads).collect(),
                    ..strip.clone()
                }))
                .collect();
            (
                std::borrow::Cow::Owned(joint_network(net, chains, max_grade)),
                strips,
            )
        }
        _ => (std::borrow::Cow::Borrowed(net), profiles.strips.clone()),
    };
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
                wanted: naves_core::profile::clearance_wanted(upper, lower),
                rail: naves_core::profile::involves_rail(upper, lower),
                level: None,
            })
        })
        // and the water under a road bridge: a railway keeps its height for it
        .chain(
            water_decks
                .iter()
                .filter(|w| !w.rail)
                .map(|w| GridCrossing {
                    stretch: w.stretch.clone(),
                    at: w.at,
                    thickness: w.thickness,
                    wanted: naves_core::water::WATER_CLEARANCE_ROW_M,
                    rail: false,
                    level: Some(w.surface),
                }),
        )
        .collect();
    // a railway's height is never pulled toward a road: a tie of a rail and a road becomes the road's height against
    // the rail's, which the joint solve solved without the road (the strips of the rails are the ones it gave)
    let banks = naves_core::corridor::road_sided(
        banks,
        &|id| naves_core::profile::is_rail_stretch(&joint, id),
        &|id, at| naves_core::profile::stretch_height_at(&joint, &strips, id, at),
    );
    let solved = solve_grid(&GridInput {
        base: &lot_shaped.heightmap,
        net: &joint,
        strips: &strips,
        held,
        water_held: beds.map_or(&[], |(_, water)| water),
        junctions,
        spans,
        crossings: &crossings,
        ties,
        banks: &banks,
        water_level,
    })?;
    // the beds are the water's: where one holds a vertex the solved ground is the bed's, so the solve cannot fill it,
    // and where the carve changed the ground the corridor did not shape the game gets the dug ground: the solve reads
    // the original ground (ruling I4), but a cutting or a lake away from the road is not the road's to undo (ruling N1)
    let mut heightmap = solved.heightmap;
    if let Some((beds, water)) = beds {
        let mut shaped = vec![false; heightmap.h.len()];
        for vertex in &solved.shaped {
            if let Some(slot) = shaped.get_mut(*vertex) {
                *slot = true;
            }
        }
        for (index, ((solved_here, (bed, ground)), &held_by_water)) in heightmap
            .h
            .iter_mut()
            .zip(beds.h.iter().zip(&base.h))
            .zip(water.iter())
            .enumerate()
        {
            // the carve writes a vertex only where it digs or builds it: the rest keep the bits of the ground's height
            let dug = bed.to_bits() != ground.to_bits();
            let by_corridor = shaped.get(index).copied().unwrap_or(false);
            // a railway's bed is the track's: its height is a constant, and the water is the one that gives way there
            // (the finding is made below)
            let by_rail = solved.rail_beds.binary_search(&index).is_ok();
            if (held_by_water && !by_rail) || (dug && !by_corridor) {
                *solved_here = *bed;
            }
        }
    }
    let mut max_cut = 0.0_f32;
    let mut max_fill = 0.0_f32;
    for (shaped, ground) in heightmap.h.iter().zip(&base.h) {
        max_cut = max_cut.max(ground - shaped);
        max_fill = max_fill.max(shaped - ground);
    }
    // the decks the solve chose, as the roads now carry them: the build's bridge checks measure the solved terrain
    // against them, the same way they measure the shaped terrain of the per-joint solve
    let (solved_profiles, solved_rails) = split_rail_strips(solved.profiles, roads);
    let solved_spans = bridge_spans(net, &solved_profiles.strips, catalog, graph);
    let buried = buried_in_decks(&solved_spans, &heightmap)?;
    let floating = floating_posts(&solved_spans, &heightmap);
    let conformed = Conformed {
        heightmap,
        max_cut_m: max_cut,
        max_fill_m: max_fill,
        // the solve reports what it could not keep as findings, not as conflicts, and it has no earthwork that could
        // be capped; what is buried in a deck and which post floats are measured above, on the solved terrain
        // what the water holds under a road or a railway is not the solve's to move: where the line wants a height other
        // than the bed's, the place is the water's finding, as in the joint solve (review finding N3)
        conflicts: beds.map_or_else(Vec::new, |(bed, _)| {
            let points: Vec<(usize, f64, bool)> = solved
                .held_footprint
                .iter()
                .map(|p| (p.vertex, p.height, p.rail))
                .collect();
            naves_core::conform::held_bed_conflicts(bed, &points)
        }),
        capped: Vec::new(),
        buried,
        floating,
    };
    let mut violations = grid_violations(&solved.findings);
    violations.extend(naves_core::gridsolve::rail_water_violations(
        &solved.rails_in_water,
    ));
    Ok((
        conformed,
        solved_profiles,
        violations,
        solved_rails,
        solved.size,
    ))
}

/// Result of [`rails_alone`]: placed track, profiles, and `(asked, made)` fit memo counts.
type RailsAlone = (Option<RailTrack>, Profiles, (u64, u64, u64));

/// The railways of a project that has no road: their track placed and its heights solved alone (there is no road to
/// solve it with). The profiles carry the findings of the solve (their `excesses`), for the build's checks. `None` and
/// no findings where the project has no rail to place.
///
/// # Errors
/// [`BuildError`] when the pieces of the game cannot be read or the heights cannot be solved.
#[expect(
    clippy::too_many_arguments,
    reason = "one input per source, and the fits kept between builds"
)]
fn rails_alone(
    read: &Read,
    rails: &naves_core::roadnet::Rails,
    base: &Heightmap,
    frame: &MapGeo,
    max_grade: f64,
    tools: &Tools,
    fits: Option<&Arc<FitCache>>,
    progress: &dyn Fn(&str),
) -> Result<RailsAlone, BuildError> {
    if !read
        .features
        .iter()
        .any(|f| matches!(f.kind, FeatureKind::Rail { .. }))
    {
        return Ok((None, Profiles::default(), (0, 0, 0)));
    }
    progress("Reading the road pieces of the game");
    let catalog = catalog_with_fits(road_catalog(tools, &tools.cache_dir)?, fits);
    let mut track = place_rails(
        &read.features,
        &read.rail_industrial,
        rails,
        &strict_nodes(rails, &read.rail_nodes),
        &catalog,
        frame.map_size_m(),
        &[],
        &RailRoads::none(),
        None,
    );
    let rails = &track.rails.clone();
    let joint = joint_network(&PlacedNetwork::default(), &track.chains, max_grade);
    let (profiles, _) = solve_clearing(
        &joint,
        base,
        &Junctions::default(),
        &[],
        &join_rails(&RoadGraph::default(), rails),
        &|_| None,
    )?;
    let (profiles, strips) = split_rail_strips(profiles, 0);
    track.solved(strips);
    track.check_grades(max_grade, &[]);
    Ok((Some(track), profiles, catalog.fits().counts()))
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
        fit_memo: (0, 0, 0),
        dips: Vec::new(),
        grid_findings: Vec::new(),
        rail_track: None,
        corridor: None,
        water: None,
        aprons: Vec::new(),
        under_aprons: BTreeMap::new(),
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
#[expect(
    clippy::too_many_arguments,
    reason = "one input per source, and the ground the water dug with the vertices it holds"
)]
fn lots_only(
    lots: &[LotArea],
    features: &[Feature],
    lakes: &[LandPolygon],
    base: &Heightmap,
    held: &[bool],
    water: &[bool],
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
    let conformed = conform_held(base, &[], &[], &patches, &[], held, water)?;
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

/// The roads, the beds of the tracks and the lots as they are built on `ground`, which no water but that of the `fords` may
/// lie on and no stone may stand on.
fn built_beside_water(
    roads: &Roads,
    beds: &[RoadStrip],
    fords: &[naves_core::water::crossings::FordZone],
    ground: &Heightmap,
) -> Vec<naves_core::water::pieces::Carriageway> {
    use naves_core::water::pieces::carriageways;
    let lots = roads
        .net
        .lots
        .as_ref()
        .map_or_else(Vec::new, |report| area_patches(&report.surfaces));
    let ford = |p: (f64, f64)| fords.iter().any(|ford| ford.holds_within(p, FORD_SHORE_M));
    let mut out = carriageways(&roads.profiles.strips, &lots, ground, &ford);
    out.extend(carriageways(beds, &[], ground, &|_| false));
    out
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
    if catalog.is_some_and(|c| {
        c.panels()
            .iter()
            .any(|panel| same_model(&panel.model, model))
    }) {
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
pub(crate) fn on_map(at: (f64, f64), frame: &MapGeo, map_size_m: f64) -> Option<(f64, f64)> {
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
    /// The pitch and roll of each of `objects`, in radians.
    tilts: Vec<(f64, f64)>,
    /// Pitch and roll that are not built, one line each.
    warnings: Vec<String>,
    /// How many of `objects` are placed models.
    placed: usize,
    /// The entries whose models replaced a bridge: they are the last of `objects`, in this order.
    bridges: Vec<u64>,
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

/// The pitch of an object on the profile of grade `grade`. A model that lies turned round (the far end of a bridge: its
/// front points against the travel) leans the other way for the same grade.
fn deck_pitch(grade: f64, turned: bool) -> f64 {
    let pitch = pitch_of_grade(grade);
    if turned { -pitch } else { pitch }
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
/// an outline in the catalog gets no shape and a warning, one per model, which is the second value. A replaced bridge
/// gets a pad at each port, as wide as the deck and [`FIT_PORT_LENGTH_M`] long, at the deck surface there,
/// [`FIT_PORT_BLEND_M`] of blend. `earthwork = "none"` switches either off.
///
/// The heights are read from `heightmap` ([`Heightmap::sample_game`]), which must be the terrain the finish edits made
/// and the fit not yet: a pad leaves the ground at the model's origin as it found it. A model's own `scale` brings its
/// outline, which a catalog gives in the model's game metres, to map metres, as does the deck the bridge was built
/// with: those sizes are not scaled by `project.scale.horizontal`, which says how big the map is, not how big the
/// game's models are. The heights are given back in real metres, which [`apply_terrain_edits`] scales once; a ring's
/// points are map metres, as they are.
fn fit_shapes(
    models: &[(u64, &PlacedModel, (f64, f64))],
    bridges: &[(u64, &BridgeReplacement, &BuiltSpan)],
    catalog: Option<&PieceCatalog>,
    frame: &MapGeo,
    heightmap: &Heightmap,
    scale: &Scale,
) -> (TerrainEdits, Vec<String>) {
    let mut edits = TerrainEdits::default();
    let mut id = 1_u64;
    let mut shapes = Vec::new();
    // the models that ask for a fit and have no outline to fit the ground to, with how often each is placed
    let mut unfitted: BTreeMap<String, usize> = BTreeMap::new();
    for (entry_id, entry, origin) in models {
        let earthwork = entry
            .earthwork
            .unwrap_or_else(|| default_earthwork(&entry.model, catalog));
        if earthwork != Earthwork::Fit {
            continue;
        }
        let Some(outline) = catalog.and_then(|catalog| catalog.placed_footprint(&entry.model))
        else {
            *unfitted.entry(model_key(&entry.model)).or_default() += 1;
            continue;
        };
        // the outline is in the model's game metres, around the point the model is placed at, its length along the local
        // x axis; those are map metres, so only the model's own scale comes on top, turned by the yaw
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
        let ground = heightmap.sample_game(origin.0, origin.1);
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
    let warnings = unfitted
        .into_iter()
        .map(|(model, count)| {
            format!(
                "{model}: the ground is not shaped to this model ({count} placed with earthwork \"fit\"): only \
                 road, rail and bridge parts have an outline for it"
            )
        })
        .collect();
    (edits, warnings)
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
/// `heightmap` is the terrain the fit shapes made: a placed model stands on the ground at its position, as the game
/// draws it (see [`placed_height`]), a replaced bridge at the deck less the model's deck height. `height_scale` is the
/// project's height multiplier: an offset in metres is that many map metres times it.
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
        let model = catalog.and_then(|c| {
            c.bridges()
                .iter()
                .find(|b| same_model(&b.model, &entry.model))
        });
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
    let mut tilts = Vec::with_capacity(resolved.models.len());
    let mut warnings = Vec::new();
    for (id, entry, (x, y)) in &resolved.models {
        let mut tilt = (entry.pitch_deg.to_radians(), entry.roll_deg.to_radians());
        let tilted = entry.pitch_deg != 0.0 || entry.roll_deg != 0.0;
        if tilted && built_upright(catalog, &entry.model) {
            warnings.push(format!(
                "edits/objects.toml, model {id} ({}): pitch_deg and roll_deg are ignored; a house, road part, \
                 junction, bridge or panel is built upright",
                entry.model
            ));
            tilt = (0.0, 0.0);
        }
        objects.push(PlacedObject {
            id: None,
            model: entry.model.clone(),
            x: *x,
            y: *y,
            yaw: entry.yaw_deg.to_radians(),
            scale: entry.scale,
        });
        heights.push(placed_height(heightmap, *x, *y, entry.height, height_scale));
        tilts.push(tilt);
    }
    let placed = objects.len();
    tilts.extend(std::iter::repeat_n((0.0, 0.0), replaced.len()));
    objects.extend(replaced);
    heights.extend(replaced_heights);
    PlacedEdits {
        objects,
        heights,
        tilts,
        warnings,
        placed,
        bridges: resolved.bridges.iter().map(|(id, ..)| *id).collect(),
        models_outside: resolved.models_outside,
        bridges_outside: resolved.bridges_outside,
        broken: resolved.broken,
    }
}

fn object_heights(
    objects: &[PlacedObject],
    heightmap: &Heightmap,
    decks: &BTreeMap<ObjectId, f64>,
    rails: &BTreeMap<ObjectId, RailLevel>,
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
                // a piece of track stands at the height of the rail's profile
                _ => object
                    .id
                    .as_ref()
                    .and_then(|id| rails.get(id))
                    .map_or(ground, |rail| narrow(rail.height)),
            }
        })
        .collect()
}

pub(crate) fn narrow(v: f64) -> f32 {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "world file heights are 32 bit floats"
    )]
    let narrowed = v as f32;
    narrowed
}

/// The classes the lots are painted with, from the decided ones: a lot keeps [`SurfaceClass::Tarmac`] where its own
/// OpenStreetMap `surface` tag says paved ([`SurfaceSource::Tag`]) and where it is a pedestrian area or a square
/// ([`SurfaceSource::Kind`]: a place people walk on is paved ground). A lot that only the roads that serve it or a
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
            let paved_by_itself = matches!(
                report.sources.get(index).copied(),
                Some(SurfaceSource::Tag | SurfaceSource::Kind)
            );
            let painted = match class {
                SurfaceClass::Tarmac if !paved_by_itself => SurfaceClass::Soil,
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
    let _span = tracing::debug_span!("fn.generate.paint_lots").entered();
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

/// Paints the ground that the water of `sheets` stands over with [`SurfaceClass::Rock`]: the only ground of the game's
/// materials that no plant grows on, so that no fern stands in a river.
fn paint_under_water(
    surfaces: &mut SurfaceGrid,
    sheets: &[naves_core::water::wet::WaterSheet],
    ground: &Heightmap,
) {
    let _span = tracing::debug_span!("fn.generate.paint_under_water").entered();
    let water = naves_core::water::wet::Sheets::of(sheets);
    let cell = surfaces.cell_m;
    let mut under: BTreeSet<usize> = BTreeSet::new();
    for sheet in sheets {
        let reach = sheet.half_length_m.hypot(sheet.half_width_m);
        let (x, y) = sheet.centre;
        if ![x, y, reach].iter().all(|v| v.is_finite()) {
            continue;
        }
        let (from, to) = (
            surfaces.cell_at(x - reach, y - reach),
            surfaces.cell_at(x + reach, y + reach),
        );
        for row in from.1..=to.1 {
            for col in from.0..=to.0 {
                let at = ((f64::from(col) + 0.5) * cell, (f64::from(row) + 0.5) * cell);
                if sheet.surface_at(at).is_some()
                    && water
                        .at(at)
                        .is_some_and(|(surface, _)| surface > ground.sample_game(at.0, at.1))
                {
                    under.extend(surfaces.cell_index(col, row));
                }
            }
        }
    }
    for index in under {
        surfaces.set_class(index, SurfaceClass::Rock);
        surfaces.set_edge(index, 0);
        surfaces.mark_under_water(index);
    }
}

/// What painting the paths came to: the metres of line painted as paving, and the metres of a path that its own
/// `surface` tag calls paved that are painted as brown earth because the ground there is no settlement (`paint_paths`).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PathPaving {
    /// Metres of a path with a paved `surface` painted with a settlement's paving.
    pub paved_m: f64,
    /// Metres of a path with a paved `surface` that stay earth: the ground under them is no settlement.
    pub earth_m: f64,
}

/// Paints the paths with lots: a path that is a street of a lot (`street: true`: a driveway or a parking aisle) and lies
/// wholly in the lots (every point of its line, not only its vertices, in some lot of `lots` or within
/// [`naves_core::lot::LOT_INSIDE_TOL_M`] of its edge) is not painted, the lot's own surface is the ground there. A street may pass from
/// one lot into another that touches it. Every other path, a footway through a lot included, a street that leaves the
/// lots and one that runs between two lots with a gap, is painted as before. `lots` are the lots that are painted (those
/// with a decision): pass no lot that is excluded. Paint the lots first.
///
/// A path whose own `surface` tag says paved is painted with [`SurfaceClass::Tarmac`] where the ground under it is a
/// settlement ([`SurfaceClass::Settlement`]: a village, a farmyard, an industrial area) or paved already, and with brown
/// earth everywhere else, so that a paved footpath or cycleway through a town stays paving there, also where a path of
/// earth crosses it. A tile has four material slots, so a tile whose palette has no room for tarmac draws those cells as
/// soil whatever is painted here; the ground report counts it ([`SurfaceClass::Tarmac`] merged into its nearest class)
/// and the figures of [`PathPaving`] say how much of the line this rule reached.
pub fn paint_paths_with(
    surfaces: &mut SurfaceGrid,
    features: &[Feature],
    lots: &[LotArea],
) -> PathPaving {
    let _span = tracing::debug_span!("fn.generate.paint_paths").entered();
    let cell = surfaces.cell_m;
    let mut painting = PathPaving::default();
    let painted: Vec<(&Feature, f64, bool)> = features
        .iter()
        .filter_map(|feature| match feature.kind {
            FeatureKind::Path {
                width_m,
                street,
                paving,
                ..
            } if !(street && line_in_lots(&feature.points, lots)) => {
                Some((feature, width_m, paving == Some(Paving::Paved)))
            }
            _ => None,
        })
        .collect();
    // what takes paving is read from the ground before any path is painted, so the order of the ways does not matter
    let mut pavement: Vec<usize> = Vec::new();
    for &(feature, width_m, _) in painted.iter().filter(|(_, _, paved)| *paved) {
        let (over, rest) = settlement_length(surfaces, &feature.points, cell);
        painting.paved_m += over;
        painting.earth_m += rest;
        for span in surfaces.stroke_spans(&feature.points, width_m) {
            pavement.extend(
                (span.from..span.to)
                    .filter_map(|col| surfaces.cell_index(col, span.row))
                    .filter(|&index| surfaces.class_of(index).is_some_and(takes_paving)),
            );
        }
    }
    for &(feature, width_m, _) in &painted {
        surfaces.stroke_hard(&feature.points, width_m, SurfaceClass::Soil);
    }
    // the paving comes last: a path of earth that crosses it does not cut it
    for index in pavement {
        surfaces.set_class(index, SurfaceClass::Tarmac);
    }
    painting
}

/// Whether a paved path is paving on ground of `class`: in a settlement, and where the ground is paved already (another
/// paved path that crosses it, a paved lot).
fn takes_paving(class: SurfaceClass) -> bool {
    matches!(class, SurfaceClass::Settlement | SurfaceClass::Tarmac)
}

/// How much of `line` lies over a cell that [takes paving](takes_paving) and how much over any other ground, in metres: the line sampled
/// every half cell. A sample is where the middle of a step lies.
fn settlement_length(surfaces: &SurfaceGrid, line: &[(f64, f64)], cell: f64) -> (f64, f64) {
    let step = (cell / 2.0).max(0.5);
    let (mut over, mut rest) = (0.0, 0.0);
    for pair in line.windows(2) {
        let [from, to] = pair else { continue };
        let length = (to.0 - from.0).hypot(to.1 - from.1);
        if !length.is_finite() || length <= 0.0 {
            continue;
        }
        let steps = (length / step).ceil().clamp(1.0, 1.0e6);
        let piece = length / steps;
        let mut taken = 0.0;
        while taken < steps {
            let share = (taken + 0.5) / steps;
            taken += 1.0;
            let at = (
                from.0 + (to.0 - from.0) * share,
                from.1 + (to.1 - from.1) * share,
            );
            if takes_paving(surfaces.at(at.0, at.1)) {
                over += piece;
            } else {
                rest += piece;
            }
        }
    }
    (over, rest)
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
    let _span = tracing::debug_span!("fn.generate.paint_roads").entered();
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

/// Paints the beds of the railways on the ground (before the lots, paths and road beds, which are painted over it): every bed that is not under a bridge is painted along its line with
/// its width and 2 m more, as [`SurfaceClass::Soil`]: the surface of the bed is gravel (design 5.2),
/// and the ground has no gravel layer yet. The path of an abandoned line (its gravel path) lies on it, painted the same. The cells it paints are hard (edge width 0), like a road bed.
pub fn paint_rails(surfaces: &mut SurfaceGrid, beds: &[RailBed]) {
    let _span = tracing::debug_span!("fn.generate.paint_rails").entered();
    for bed in beds.iter().filter(|bed| bed.shaped) {
        surfaces.stroke_hard(
            &bed.points,
            bed.width_m + ROAD_BED_MARGIN_M,
            SurfaceClass::Soil,
        );
    }
}

/// What [`rail_bed_violations`] reads: the rails' beds and the stretch of each of their pieces, the placed roads and
/// their strips, the ground before the shaping and the terrain after it.
struct RailCheck<'a> {
    beds: &'a [RoadStrip],
    ids: &'a [String],
    net: &'a PlacedNetwork,
    road_strips: &'a [RoadStrip],
    base: &'a Heightmap,
    shaped: &'a Heightmap,
}

/// How far the shaped ground may be from what the rail's claim or the road's profile says, in metres.
const ATTRIBUTION_TOL_M: f64 = 0.3;

/// The findings about the earthwork of the railways: `rail_earthwork_large` for each run of a stretch whose cut or fill
/// at the bed exceeds [`naves_core::rail::RAIL_EARTHWORK_REPORT_M`], and `road_rail_conflict` for each road finding in
/// `found` ([`Rule::RoadNotDrivable`], [`Rule::RoadMissesTerrain`], [`Rule::RoadConflict`]) that the rail caused:
///
/// - a rail's bed or slopes claim the place ([`claim_at`]);
/// - a placed road lies there, within its own reach (its bed, shoulder ring and a cell), so that the finding is about a
///   road and not about two rails or ground held by hand;
/// - the shaped terrain there is the rail's: between the original ground and the rail's height, and not at the height
///   of the road's own profile, and moved from the original ground. A road that fails with the terrain at its own profile fails for its own reasons (its
///   grade, its cross fall) and is left alone.
///
/// The conflict comes in addition to the road's own finding (the count of road findings stays what it was), once for each
/// pair of stretches and 50 m square. A conflict that conform found between two rails, or between a rail and ground
/// held by hand, has no road near it: it stays the plain `road_conflict` finding it was.
fn rail_bed_violations(check: &RailCheck<'_>, found: &[Violation]) -> Vec<Violation> {
    let mut out = Vec::new();
    for large in large_earthwork(check.beds, check.ids, check.base) {
        out.push(Violation {
            rule: Rule::RailEarthworkLarge,
            at: large.at,
            message: format!(
                "railway stretch {} needs a {} of {:.1} m at its bed, more than {:.0} m; the track keeps its limits and \
                 the ground is shaped to it",
                large.stretch,
                if large.fill { "fill" } else { "cut" },
                large.depth_m,
                naves_core::rail::RAIL_EARTHWORK_REPORT_M
            ),
        });
    }
    let cell = f64::from(check.base.cell_m);
    let mut seen: BTreeSet<(String, String, i64, i64)> = BTreeSet::new();
    for v in found.iter().filter(|v| {
        matches!(
            v.rule,
            Rule::RoadNotDrivable | Rule::RoadMissesTerrain | Rule::RoadConflict
        )
    }) {
        let Some(claim) = claim_at(check.beds, check.base, v.at) else {
            continue;
        };
        let (Some(road), Some(road_height)) = (
            nearest_road(check.net, cell, v.at),
            profile_height_at(check.road_strips, cell, v.at),
        ) else {
            continue;
        };
        let ground = f64::from(check.base.sample(v.at.0, v.at.1).height);
        let shaped = f64::from(check.shaped.sample(v.at.0, v.at.1).height);
        let rails = (shaped - ground).abs() > ATTRIBUTION_TOL_M
            && shaped >= ground.min(claim.height) - ATTRIBUTION_TOL_M
            && shaped <= ground.max(claim.height) + ATTRIBUTION_TOL_M
            && (shaped - road_height).abs() > ATTRIBUTION_TOL_M;
        let rail = check
            .beds
            .get(claim.strip)
            .and_then(|strip| strip.slots.get(claim.segment))
            .and_then(|slot| check.ids.get(*slot));
        let Some(rail) = rail.filter(|_| rails) else {
            continue;
        };
        // a floor of the 50 m square the place lies in
        #[expect(
            clippy::cast_possible_truncation,
            reason = "map coordinates are far below i64"
        )]
        let square = (
            (v.at.0 / 50.0).floor() as i64,
            (v.at.1 / 50.0).floor() as i64,
        );
        if seen.insert((road.clone(), rail.clone(), square.0, square.1)) {
            out.push(Violation {
                rule: Rule::RoadRailConflict,
                at: v.at,
                message: format!(
                    "road stretch {road} cannot be kept where the bed or slopes of railway stretch {rail} hold the \
                     ground (the railway keeps its profile): {}",
                    v.message
                ),
            });
        }
    }
    out
}

/// The stretch of the placed road nearest to `at` (by the straight from the start to the end of each piece) among
/// those whose bed, shoulder ring and one cell reach it; `None` where no road does.
fn nearest_road(net: &PlacedNetwork, cell: f64, at: (f64, f64)) -> Option<String> {
    net.roads
        .iter()
        .map(|road| {
            let line = [(road.start.x, road.start.y), (road.end.x, road.end.y)];
            let reach = naves_core::conform::core_reach_m(road.width / 2.0, cell) + cell;
            (polyline_distance(&line, at), reach, &road.slot.stretch)
        })
        .filter(|(d, reach, _)| d.is_finite() && d <= reach)
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, _, stretch)| stretch.clone())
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
    painting: PathPaving,
) -> RoadStats {
    let mut stats = RoadStats {
        stretches: roads.graph.stretches.len(),
        pieces: roads.net.roads.len(),
        max_cut_m: roads.conformed.as_ref().map_or(0.0, |c| c.max_cut_m),
        max_fill_m: roads.conformed.as_ref().map_or(0.0, |c| c.max_fill_m),
        paved_path_m: painting.paved_m,
        paved_path_earth_m: painting.earth_m,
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
    let _span = tracing::debug_span!("stage.decide_ground").entered();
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

/// [`generate_with`] with `changes` made on the roads and driveways, as the building stage would make them, but without the
/// buildings: the map a plan of the buildings is placed on ([`naves_core::buildings::place`]), for tools that measure
/// one. With the building stage on, what its own plan says of a road comes first.
///
/// # Errors
/// As [`generate`].
pub fn generate_changed(
    project_dir: &Path,
    project: &Project,
    tools: &Tools,
    stages: Stages,
    changes: &RoadChanges,
    progress: &dyn Fn(&str),
) -> Result<Generated, BuildError> {
    let thread_count = crate::threads::threads(stages.threads, &|key| std::env::var_os(key))?;
    crate::threads::in_pool_with_progress(thread_count, progress, |report| {
        generate_in_pool(
            project_dir,
            project,
            tools,
            stages,
            None,
            Some(changes),
            WithoutPlants::LeaveOut,
            &Stop::NEVER,
            report,
        )
    })?
}

/// [`generate_with`] with the source layer already read: with `Some(source)` the extract and the edits are not read
/// again (the editor has them), with `None` they are read from `project_dir`. This is the one pipeline.
///
/// # Errors
/// As [`generate`].
pub fn generate_from(
    project_dir: &Path,
    project: &Project,
    tools: &Tools,
    stages: Stages,
    source: Option<Source>,
    progress: &dyn Fn(&str),
) -> Result<Generated, BuildError> {
    let never = &Stop::NEVER;
    generate_until(project_dir, project, tools, stages, source, never, progress)
}

/// [`generate_from`] that ends early once `stop` is asked. It looks at it between the steps, in every iteration and round of
/// the corridor solver and in every tile of the planting; the longest it goes without a look is while the waterways are moved off
/// the spurs of the terrain.
///
/// # Errors
/// As [`generate`], and [`BuildError::Stopped`].
pub fn generate_until(
    project_dir: &Path,
    project: &Project,
    tools: &Tools,
    stages: Stages,
    source: Option<Source>,
    stop: &Stop,
    progress: &dyn Fn(&str),
) -> Result<Generated, BuildError> {
    let thread_count = crate::threads::threads(stages.threads, &|key| std::env::var_os(key))?;
    crate::threads::in_pool_with_progress(thread_count, progress, |report| {
        let without = WithoutPlants::LeaveOut;
        generate_in_pool(
            project_dir,
            project,
            tools,
            stages,
            source,
            None,
            without,
            stop,
            report,
        )
    })?
}

#[expect(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "the pipeline is one list of steps, in the order they run, and each is a few lines"
)]
pub(crate) fn generate_in_pool(
    project_dir: &Path,
    project: &Project,
    tools: &Tools,
    stages: Stages,
    source: Option<Source>,
    given: Option<&RoadChanges>,
    without: WithoutPlants,
    stop: &Stop,
    progress: &dyn Fn(&str),
) -> Result<Generated, BuildError> {
    if project.sources.dem.is_empty() {
        return Err(BuildError::NoDem);
    }
    // `[rail] build = false` is the rail stage off, for the whole build, and `[water] build = false` the water stage
    let rail_turned_off = stages.rail && !project.rail.build;
    let water_turned_off = stages.water && !project.water.build;
    let stages = built_stages(stages, project);
    progress("Reading the elevation data");
    let dem = {
        let _span = tracing::debug_span!("stage.dem_open").entered();
        let dem_files: Vec<PathBuf> = project
            .sources
            .dem
            .iter()
            .map(|p| project_dir.join(p))
            .collect();
        Dem::open(&dem_files)?
    };
    progress("Sampling the heightmap");
    let dem_map = {
        let _span = tracing::debug_span!("stage.heightmap").entered();
        build_heightmap(project, &dem)?
    };
    stop.check()?;
    // the project's OSM copy is loaded once for the surfaces, the place names and the roads
    let osm_span = tracing::debug_span!("stage.osm_read").entered();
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
        stages.rail,
        stages.water,
        source,
        osm_data.as_deref(),
        progress,
    )?;
    // the town streets are made small before anything reads them: the roads, the lots, the ground and the plants
    let mut changed_roads = stages.small_streets.then(|| {
        change_streets(
            &mut read,
            stages.street_pieces,
            osm_data.as_deref(),
            &frame,
            &project.scale,
        )
    });
    let (mut overrides, unprojected) = generated_edits(project_dir, &read.objects, &frame)?;
    let new_ids: BTreeSet<&ObjectId> = read.objects.objects.iter().map(|e| &e.object).collect();
    // the edits of the buildings go to their stage, which matches them by id alone (design 6.9); with the stage off
    // there is no building to take one, and no other stage may: they wait in their file, as those of the poles and the
    // trees do
    let (building_edits, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut overrides.edits)
        .into_iter()
        .partition(|edit: &PinnedEdit| edit.id.preset == BUILDING_PRESET);
    overrides.edits = rest;
    // the buildings the user wants back that the plan drops
    let wanted: Vec<ObjectId> = read
        .objects
        .wanted
        .iter()
        .map(|wanted| wanted.object.clone())
        .collect();
    // whether the buildings are built: their switch, the project's own, and something to build comes later
    let buildings_switch = stages.buildings && project.buildings.enabled;
    // what can be planted, before the long steps
    let plant_inputs = plant_inputs(
        project_dir,
        project,
        tools,
        stages,
        &overrides.edits,
        without,
    )?;
    let stages = Stages {
        vegetation: plant_inputs.vegetation,
        ..stages
    };
    let listed_tree_cover = &project.sources.tree_cover;
    let project = plant_inputs.without_cover.as_ref().unwrap_or(project);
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
    drop(osm_span);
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
    stop.check()?;
    // the buildings: which of OpenStreetMap stand and how, as what, and what that changes on the roads. The plan reads
    // the roads as they are after the small streets and before the driveways are cut, so that its changes name the
    // stretches the build places; the driveways are cut here, so that nothing after this step sees the ones that go
    let mut prepared: Option<building_stage::Prepared> = None;
    let mut plan: Option<BuildingPlan<'_>> = None;
    if buildings_switch {
        prepared = building_stage::prepare(&building_stage::Inputs {
            project,
            frame: &frame,
            tools,
            osm: osm_data.as_deref(),
            extract: &read.extract,
            way_edits: &read.way_edits,
            edits: &building_edits,
            wanted: &wanted,
            features: &read.features,
            lots: &lots,
            stop,
            progress,
        })?;
    }
    if let Some(found) = prepared.as_ref() {
        stop.check()?;
        let cell_m = project.map_size_m() / f64::from(project.grid.terrain_size);
        let made = found.plan(project, &dem_map, cell_m);
        // what the plan changes on the roads joins the grey parts of the small streets of the same stretches
        read.changes.merge(&made.changes);
        // both stages' changes, from the features before the driveways are cut
        changed_roads = Some({
            let names = way_names(&read, osm_data.as_deref());
            found.changed_roads(&read.changes, &names)
        });
        plan = Some(made);
    }
    // the changes of a plan that is placed by the caller ([`generate_changed`]), behind those of the stage's own plan
    if let Some(changes) = given {
        read.changes.merge(changes);
    }
    // once, with what both say: a second cut would measure its metres on a driveway that is shorter already
    if prepared.is_some() || given.is_some() {
        cut_driveways(&mut read.features, &read.changes);
    }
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
        project.rail.max_grade,
        project.water.lake_depth_m,
        stop,
        progress,
    )?;
    stop.check()?;
    let mut heightmap = roads
        .conformed
        .as_ref()
        .map_or_else(|| base.clone(), |c| c.heightmap.clone());
    // kept to know what the user shapes from here on, which the water leaves alone and the buildings may not change
    let before_finish = (roads.water.is_some() || prepared.is_some()).then(|| heightmap.clone());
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
    // the railways' track pieces were placed and solved with the roads (rail stage on)
    let had_rails = roads.rail_track.is_some();
    let mut corridor = roads.corridor.take();
    let mut rail_track = roads.rail_track.take().unwrap_or_default();
    // the rails' beds as the terrain was shaped to them, and the stretch of each piece, for the checks below
    let rail_beds = rail_track.bed_strips(&rail_track.strips, true);
    let rail_ids = rail_track.piece_stretches();
    let mut features = read.features;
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
    let (fits, unfitted) = fit_shapes(
        &resolved.models,
        &resolved.bridges,
        roads.catalog.as_ref(),
        &frame,
        &heightmap,
        &project.scale,
    );
    // the fit pads are the build's own earthwork, not the user's edits: what they come to is not part of the terrain
    // report
    let (_fit_report, _) = apply_terrain_edits(
        &mut heightmap,
        &dem_map,
        &fits,
        Stage::Finish,
        &frame,
        &project.scale,
        &way_exists,
    );
    // no rail object stands outside the map; what is left out is a `rail_gap` finding
    let edge_found = drop_outside_the_map(&mut rail_track.objects, project.map_size_m());
    rail_track.violations.extend(edge_found);
    // the rail on ground that lies in water: the track of a stretch on the ground and its trackbed
    let rail_water = water_test(
        sources
            .osm
            .as_ref()
            .map_or(&[][..], |o| o.polygons.as_slice()),
        &frame,
    );
    let on_ground: Vec<(&str, &[(f64, f64)])> = rail_track
        .beds
        .iter()
        .filter(|b| b.shaped)
        .map(|b| (b.stretch.as_str(), b.points.as_slice()))
        .collect();
    // a trackbed that was interrupted in water has been reported there; the rest of it that is still in water (a bit
    // of a metre where a cut cannot reach a line's end) is the same site
    let found = rail_in_water_violations(&on_ground, &rail_water);
    let found = water_findings_not_reported(&rail_track.violations, found);
    rail_track.violations.extend(found);
    let mut rail = had_rails.then(|| rail_track.report(&rail_beds, &base));
    if let Some(report) = rail.as_mut() {
        report.on_road = on_road_sites(
            &rail_track.on_road_runs,
            corridor.as_ref(),
            &rail_track.clearance,
            &rail_track.rails,
        );
    }
    let mut generated = road_objects(&roads.net);
    generated.extend(std::mem::take(&mut rail_track.objects));
    // the terrain is final: what its ground is made of (the stones of the water are chosen by it)
    stop.check()?;
    let (mut surfaces, mut warnings) = decide_ground(project, &sources, &heightmap, progress)?;
    stop.check()?;
    // the visible water of the map: the pieces of every reach, the stones and the lake planes (water plan Task 6). They
    // go in before the user's edits, so that an edit may be pinned to the identity of a water object
    let mut left_out_water: Vec<Violation> = Vec::new();
    let water_surfaces = roads.water.as_ref().and_then(|plan| {
        let catalog = roads.catalog.as_ref()?;
        let built = built_beside_water(&roads, &rail_beds, &plan.fords, &heightmap);
        let rocky = |p: (f64, f64)| {
            matches!(
                surfaces.at(p.0, p.1),
                SurfaceClass::Rock | SurfaceClass::Snow
            )
        };
        // moss under conifers, leaves under deciduous trees, sand elsewhere
        let bed_ground = |p: (f64, f64)| match surfaces.at(p.0, p.1) {
            SurfaceClass::ForestConifer => naves_core::catalog::BedGround::Moss,
            SurfaceClass::ForestDeciduous => naves_core::catalog::BedGround::Leaf,
            _ => naves_core::catalog::BedGround::Sand,
        };
        let lay = |spans: &naves_core::water::crossings::Spans,
                   planes: &naves_core::water::pieces::LakePlanes| {
            naves_core::water::pieces::surface_objects_beside(
                &heightmap,
                &plan.network,
                &plan.levels,
                planes,
                catalog,
                project.vegetation.seed,
                spans,
                &naves_core::water::pieces::Beside {
                    roads: &built,
                    bare: &rocky,
                    bed: &bed_ground,
                },
            )
        };
        // a large lake is not given up for a few metres of its shore
        let ponds = plan
            .network
            .lakes
            .iter()
            .filter(|lake| lake.area_m2() < POND_M2)
            .map(|lake| lake.id.as_str())
            .collect();
        let (laid, told) = lay_water(&roads, plan, ponds, &heightmap, &lay, stop, progress);
        left_out_water = told;
        Some(laid)
    });
    stop.check()?;
    // the ridges of one vertex that are left between two waters of a river
    if let (Some(plan), Some(laid), Some(before)) = (
        roads.water.as_ref(),
        water_surfaces.as_ref(),
        before_finish.as_ref(),
    ) {
        let built = built_beside_water(&roads, &rail_beds, &plan.fords, &heightmap);
        let by_hand = shaped_by_hand(&dem_map, &base, before, &heightmap);
        dig_river_islands(
            &plan.network,
            &laid.sheets,
            &built,
            &by_hand,
            &mut heightmap,
            progress,
        );
    }
    let water_report = roads
        .water
        .as_ref()
        .zip(water_surfaces.as_ref())
        .map(|(plan, surfaces)| WaterReport::of(plan, surfaces, &heightmap));
    for line in water_report.iter().flat_map(WaterReport::log_lines) {
        progress(&line);
    }
    // how far the user's bridge replacements stand above their spans' decks, in game metres, by span
    let raised: BTreeMap<String, f64> = resolved
        .bridges
        .iter()
        .map(|(_, entry, span)| (span.id.clone(), entry.offset_m * project.scale.height))
        .collect();
    // a map without roads has read no catalogue, and a road part the user placed with a tilt still has to be found: it
    // is built upright
    let tilted_road_parts: Vec<_> = resolved
        .models
        .iter()
        .filter(|(_, entry, _)| {
            roads.catalog.is_none()
                && (entry.pitch_deg != 0.0 || entry.roll_deg != 0.0)
                && in_road_catalog_folder(&model_key(&entry.model))
        })
        .collect();
    let mut unread_for_tilts = Vec::new();
    let read_for_tilts = if tilted_road_parts.is_empty() {
        None
    } else {
        match road_catalog(tools, &tools.cache_dir) {
            Ok(catalog) => Some(catalog),
            // nothing else on this map needs the road models: it is generated without them
            Err(error) => {
                unread_for_tilts.extend(tilted_road_parts.iter().map(|(id, entry, _)| {
                    format!(
                        "edits/objects.toml, model {id} ({}): it has pitch_deg or roll_deg, which a road part, junction, \
                         bridge or panel ignores, but the road models cannot be read to tell whether it is one: {error}",
                        entry.model
                    )
                }));
                None
            }
        }
    };
    let placed_edits = apply_object_edits(
        &mut generated,
        resolved,
        &heightmap,
        project.scale.height,
        roads.catalog.as_ref().or(read_for_tilts.as_ref()),
    );
    // the edits of poles go to the power stage, which matches them by id; with the stage off there is no pole to
    // take one, and no other stage may: they wait in their file
    let (power_edits, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut overrides.edits)
        .into_iter()
        .partition(|edit: &PinnedEdit| edit.id.preset == POWER_PRESET);
    overrides.edits = rest;
    // and those of the forest objects to their stage, which matches them by id; with it off they wait in their file
    let (forest_edits, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut overrides.edits)
        .into_iter()
        .partition(|edit: &PinnedEdit| edit.id.preset == FOREST_PRESET);
    overrides.edits = rest;
    // and those of the rocks to theirs, which follows them by place
    let (rock_edits, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut overrides.edits)
        .into_iter()
        .partition(|edit: &PinnedEdit| edit.id.preset == ROCK_PRESET);
    overrides.edits = rest;
    // and those of the crosses to their stage, which follows them by place too
    let (cross_edits, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut overrides.edits)
        .into_iter()
        .partition(|edit: &PinnedEdit| edit.id.preset == CROSS_PRESET);
    overrides.edits = rest;
    // and those of the trees to the vegetation stage, which follows them by place (design 9.3)
    let (tree_edits, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut overrides.edits)
        .into_iter()
        .partition(|edit: &PinnedEdit| edit.id.preset == TREE_PRESET);
    overrides.edits = rest;
    // and those of the pipes and the slabs, which are laid after the other objects
    let (last_edits, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut overrides.edits)
        .into_iter()
        .partition(|edit: &PinnedEdit| {
            edit.id.preset == naves_core::culvert::PIPE_PRESET || edit.id.preset == APRON_PRESET
        });
    overrides.edits = rest;
    let mut water_findings: Vec<Violation> = Vec::new();
    let mut water_warnings: Vec<String> = Vec::new();
    if let Some(surfaces) = water_surfaces.as_ref() {
        generated.extend(surfaces.objects.iter().cloned());
        water_findings.clone_from(&surfaces.findings);
        water_warnings.clone_from(&surfaces.warnings);
    }
    let (placed, mut orphans, applied) = apply_overrides(&generated, &overrides);
    // what the build applied of these objects: the edits of the old `edits/overrides.toml` are not objects.toml entries
    let mut edited = applied.iter().filter(|id| new_ids.contains(id)).count();
    let mut objects = sorted(placed);
    // the buildings the user moved that OpenStreetMap has no more stand as objects of their own, at the height of the
    // ground, so that what follows has them in the way and they hold their ground
    if let Some(found) = prepared.as_ref() {
        let user = found.user();
        objects.extend(user.orphan_objects.iter().cloned());
        edited += user
            .applied
            .iter()
            .filter(|id| new_ids.contains(id))
            .count();
        orphans.extend(user.orphans.iter().cloned());
    }
    let mut heights = object_heights(
        &objects,
        &heightmap,
        &decks,
        &rail_track.levels,
        roads.catalog.as_ref(),
        &generated,
    );
    // a water piece stands with its origin below the water surface it shows, and a lake plane with its origin under the
    // level of its lake: the game's own figures, which `surface_objects` has solved. A stone
    // lies as its slope asks, but one the user has moved stands on the ground of its new place
    let water_levels: BTreeMap<ObjectId, naves_core::water::pieces::Level> = water_surfaces
        .as_ref()
        .map_or_else(BTreeMap::new, |surfaces| {
            let mut levels = surfaces.levels.clone();
            for id in &applied {
                if naves_core::water::pieces::is_stone(id) {
                    levels.remove(id);
                }
            }
            levels
        });
    for (object, height) in objects.iter().zip(heights.iter_mut()) {
        if let Some(level) = object.id.as_ref().and_then(|id| water_levels.get(id)) {
            *height = narrow(level.height);
        }
    }
    // a rail bridge stands with its rail top where the track's rail heads are, `RAIL_HEAD_ABOVE_PROFILE_M` above the profile: its
    // origin is the deck's height below that
    for (object, height) in objects.iter().zip(heights.iter_mut()) {
        if let Some(deck) = object
            .id
            .as_ref()
            .and_then(|id| rail_track.deck_offsets.get(id))
        {
            *height -= narrow(*deck - naves_core::rail::RAIL_HEAD_ABOVE_PROFILE_M);
        } else if let Some(id) = object
            .id
            .as_ref()
            .filter(|id| rail_track.levels.contains_key(*id))
        {
            // the track and what stands on it sink into the bed (ruling R38)
            *height -= narrow(rail_track.sink_of(id));
        }
    }
    // the pipes of the culverts come last, each scaled and at the height of its bottom
    // the road as built is what the pipes lie under: the finished terrain under it
    let road_at = |p: (f64, f64)| f64::from(heightmap.sample(p.0, p.1).height);
    let own = culverts_without_water(&roads.net.bridge_fits, roads.water.as_ref());
    let mut pipes = pipe_objects(&own, &road_at);
    // the water goes under the roads and the tracks in rows of pipes, from bed to bed
    let sheets = water_surfaces.as_ref().map_or(&[][..], |w| &w.sheets);
    let led = water_pipes((&roads, &rail_track), sheets, &heightmap);
    if !led.rows.is_empty() {
        progress(&format!(
            "Culverts: {} rows of {} pipes lead the water under roads and tracks",
            led.rows.len(),
            led.rows.iter().map(|row| row.pipes.len()).sum::<usize>()
        ));
    }
    // what the build tells about its culverts follows the pipes that are laid
    let culverts_told = culvert_violations(&roads.net, &pipes, &led.rows);
    let mut taken = Vec::new();
    for row in &led.rows {
        pipes.extend(row.pipes.iter().cloned());
        taken.extend(row.taken.iter().cloned());
    }
    // and the streams run into the fill of a road through a pipe of their own, and the rivers where the ground closes them
    let (mouths, closed) = water_mouths(&roads, sheets, &taken, &pipes, &heightmap);
    if !mouths.is_empty() {
        progress(&format!(
            "Culvert mouths: {} pipes where streams and rivers run into the fill of a road or a track",
            mouths.len()
        ));
    }
    let slab = roads
        .catalog
        .as_ref()
        .and_then(naves_core::bridgekind::panel_slab);
    let slabs = slab.map_or_else(Vec::new, |slab| apron_objects(&roads.aprons, slab));
    let pipe_leans: BTreeMap<ObjectId, (String, f64, f64)> = pipes
        .iter()
        .filter_map(|pipe| {
            let id = pipe.object.id.clone()?;
            Some((id, (pipe.object.model.clone(), pipe.pitch, pipe.roll)))
        })
        .collect();
    let laid_last = pipes
        .into_iter()
        .chain(mouths)
        .map(|pipe| (pipe.object, pipe.height))
        .chain(
            slabs
                .iter()
                .map(|(slab, height, _)| (slab.clone(), *height)),
        )
        .collect();
    let last = edit_laid_last(laid_last, last_edits.clone(), &heightmap);
    orphans.extend(last.orphans.iter().cloned());
    edited += last
        .applied
        .iter()
        .filter(|id| new_ids.contains(id))
        .count();
    let (mut closed_water, carrying) = {
        let placed: Vec<PlacedObject> = last.placed.iter().map(|(o, _)| o.clone()).collect();
        let carrying = slab.map_or_else(Carrying::default, |slab| {
            Carrying::of(&roads.aprons, slab, &slabs, &placed)
        });
        (closed_water_findings(&closed, &placed), carrying)
    };
    // what the user placed or replaced, of all objects: what the wires are reported over and the models a finding of
    // the buildings tells from a piece of road
    let users: Vec<PlacedObject> = if stages.power || buildings_switch {
        let replaced: BTreeMap<&ObjectId, &str> = overrides
            .edits
            .iter()
            .chain(&last_edits)
            .filter_map(|edit| match &edit.edit {
                Override::Replaced { model } => Some((&edit.id, model.as_str())),
                _ => None,
            })
            .collect();
        objects
            .iter()
            .chain(last.placed.iter().map(|(object, _)| object))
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
    // the outline of every model the user put, as the findings of the buildings read them: the rings of `around` hold
    // every solid object the build placed, a piece of road among them
    let user_models = area_surroundings(&[], &[], &footprints(&users, &[], roads.catalog.as_ref()));
    // the placed models come after the generated objects, the replaced bridges after them
    let placed_at = objects.len();
    let bridge_entries: Vec<(usize, u64)> = (placed_at + placed_edits.placed..)
        .zip(placed_edits.bridges.iter().copied())
        .collect();
    objects.extend(placed_edits.objects);
    heights.extend(placed_edits.heights);
    for (object, height) in last.placed {
        objects.push(object);
        heights.push(narrow(height));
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
    let mut around = (stages.vegetation
        || stages.power
        || stages.crosses
        || stages.keep_surroundings
        || prepared.is_some())
    .then(|| {
        // a piece of water lies under the banks and the shore for the most part: it keeps free what is water
        let solid: Vec<PlacedObject> = objects
            .iter()
            .filter(|o| {
                o.id.as_ref().is_none_or(|id| {
                    !water_levels.contains_key(id) || naves_core::water::pieces::is_stone(id)
                })
            })
            .cloned()
            .collect();
        let mut placed_outlines = footprints(&solid, &[], roads.catalog.as_ref());
        // a model the building catalogue knows keeps its real rectangle free instead of the square of 2 m: the build
        // places the buildings itself, and a model the user put where one of them stands is that size
        if let Some(found) = prepared.as_ref() {
            for (outline, object) in placed_outlines.iter_mut().zip(&solid) {
                if let Some(real) = found.real_outline(object) {
                    *outline = real;
                }
            }
        }
        let deck_outlines = footprints(&[], &spans, roads.catalog.as_ref());
        let mut around =
            road_surroundings(&roads.graph, &roads.net, &features, roads.catalog.as_ref());
        around.merge(area_surroundings(
            &painted,
            &deck_outlines,
            &placed_outlines,
        ));
        // the beds of the railways as the terrain was shaped to them, the decks of their bridges and the beds that got no
        // track. The pieces of track are placed models and keep their own outline free (the catalog knows the size of a
        // piece of track), but that outline is the width of the rails at the sleepers: the bed and its ballast beside it
        // and the bridges' decks are not part of it (before this, a rail model had no outline in the catalog at all and
        // stood in a 2 m square at its origin, which left the track between two pieces to the trees)
        let (decks, unlaid) = rail_track.keep_free(&rail_beds, &rail_ids);
        around.merge(rail_bed_surroundings(&rail_beds, &decks, &unlaid));
        // the railways as lines, so that what follows a line follows a railway the build moved
        let half_of: BTreeMap<&str, f64> = rail_track
            .beds
            .iter()
            .map(|bed| (bed.stretch.as_str(), bed.width_m / 2.0))
            .collect();
        around.lines.extend(rail_lines(
            &rail_track.chains,
            &rail_track.rails,
            &features,
            &|id| half_of.get(id).copied().unwrap_or(0.0),
        ));
        if let Some(data) = osm_data.as_deref() {
            let none = OsmLand::default();
            let mut drawn = osm_surroundings(
                data,
                sources.osm.as_ref().unwrap_or(&none),
                &frame,
                &project.scale,
                true,
            );
            // the waterways the build moved are followed, and kept free, where it built them
            if let Some(water) = roads.water.as_ref() {
                drawn.move_water(&water.moved);
                let sheets = water_surfaces.as_ref().map_or(&[][..], |w| &w.sheets);
                around.merge(water_surroundings(&water.network, sheets, &heightmap));
            }
            around.merge(drawn);
        }
        around
    });
    // where the build places the buildings, OpenStreetMap's own keep nothing free any more: the placed ones do
    if let Some(around) = around.as_mut().filter(|_| prepared.is_some()) {
        around.drop_kind(KeepKind::Building);
    }
    // the buildings stand on the finished terrain and before the power lines: the ground they shape is the ground of
    // everything after them, and what stands is in the way of the poles and the plants
    let mut buildings: Option<BuildingStage> = None;
    let mut building_findings: Vec<Violation> = Vec::new();
    let mut building_report: Option<naves_core::buildings::BuildingReport> = None;
    let mut buildings_at = objects.len();
    if let (Some(found), Some(made), Some(around)) =
        (prepared.as_ref(), plan.as_ref(), around.as_mut())
    {
        stop.check()?;
        // the ground the buildings may not change: what a road, a rail, water or a lot holds, and what the user shaped by
        // hand, which the earthwork of the fit pads is part of
        let shaped = before_finish.as_ref().map_or_else(
            || vec![false; heightmap.h.len()],
            |before| shaped_by_hand(&dem_map, &base, before, &heightmap),
        );
        let fixed = building_stage::fixed_ground(&heightmap, around, &[&held, &shaped]);
        progress("Placing the buildings");
        let (built, faults) = building_stage::place_all(
            found,
            made,
            around,
            &heightmap,
            &fixed,
            project.map_size_m(),
            &project.scale,
            stop,
        )?;
        // how far the ground under each building that stands was moved, read once for the findings and the report:
        // the terrain as it is here is the one they shaped
        let pads =
            naves_core::buildings::pads_moved(&heightmap, &built.heightmap, &built.buildings);
        // what the build tells of the buildings (design 6.10), before the terrain and the plan are handed on
        building_findings =
            naves_core::buildings::findings(&naves_core::buildings::FindingsInput {
                plan: made,
                sites: found.sites(),
                built: &built,
                faults: &faults,
                around,
                placed: &user_models,
                pads: &pads,
                user: found.user(),
                map_m: project.map_size_m(),
            });
        let (stage, shaped_terrain) = building_stage::finish(found, made, built, faults);
        heightmap = shaped_terrain;
        warnings.extend(stage.warnings.iter().cloned());
        // their objects come after the ones before them and before the poles, and what stands keeps its ground free
        // where the buildings of OpenStreetMap did
        buildings_at = objects.len();
        building_stage::stand(&stage, around, &mut objects, &mut heights);
        // a building stands up to 60 m from its place, so a driveway that the plan keeps can run through one: it is cut
        // at the first wall before the paths are painted, the walkability checked and the plants placed, and what keeps
        // a path free of trees is that of the driveway as it is cut now
        let walls: Vec<&[(f64, f64)]> = stage
            .buildings
            .iter()
            .map(|building| building.outline.as_slice())
            .collect();
        let cuts = cut_at_walls(&mut features, &walls, &around.lines);
        if cuts.cut + cuts.gone > 0 {
            paths_as_built(around, &features);
            tracing::debug!(
                "buildings: {} driveway(s) end at a wall, {} go",
                cuts.cut,
                cuts.gone
            );
        }
        // the numbers of the stage for the report, after the walls: what the plan did and what the buildings did
        building_report = Some(naves_core::buildings::report(
            &naves_core::buildings::ReportInput {
                plan: plan.as_ref(),
                buildings: &stage.buildings,
                dropped: &stage.dropped,
                earth: stage.earth,
                pads: &pads,
                sites: found.sites(),
                skipped: found.skipped(),
                // a building that stands by an edit alone has no building in OpenStreetMap, and is counted beside them
                user_only: found.user().orphan_objects.len(),
                features: found.features(),
                graph: found.graph(),
                walls: cuts,
            },
        ));
        buildings = Some(stage);
    }
    // with the stage on and nothing to build, the section is there and all zeros
    if buildings_switch && building_report.is_none() {
        building_report = Some(naves_core::buildings::BuildingReport::default());
    }
    // the map as built, for the power lines and the plants: with the buildings that stand in it, which keep their own
    // ground free and are in the way of the poles, so it is made after them
    let surroundings = around.clone().filter(|_| stages.keep_surroundings);
    let road_graph = stages.keep_surroundings.then(|| roads.graph.clone());
    let water_built = roads
        .water
        .as_ref()
        .filter(|_| stages.keep_surroundings)
        .map(|plan| WaterBuilt {
            network: plan.network.clone(),
            levels: plan.levels.clone(),
            crossings: plan.crossings.clone(),
            spans: plan.spans.clone(),
            sheets: water_surfaces
                .as_ref()
                .map_or_else(Vec::new, |laid| laid.sheets.clone()),
            strips: roads
                .profiles
                .strips
                .iter()
                .chain(&rail_track.strips)
                .cloned()
                .collect(),
        });
    // the power lines: poles on the finished terrain, then the strips of their lines as built
    let power = if let Some(around) = around.as_mut().filter(|_| stages.power) {
        // its time, which `building-check walls` reads beside the findings of the wires
        let _span = tracing::debug_span!("stage.power").entered();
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
            placed: &user_models,
            decks: &deck_surfaces(&spans, roads.catalog.as_ref(), &raised),
            // the tops of the buildings that stand: a wire keeps a metre above them
            roofs: &buildings
                .as_ref()
                .map_or_else(Vec::new, building_stage::roofs),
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

    // of all objects, the poles too (they stand upright)
    // track that is pitched (see `PITCH_PIECES`) is tilted by the grade of its profile
    // how a pipe leans with its bed, but not the model the user put in its place
    let lean_of = |object: &PlacedObject| {
        let (model, pitch, roll) = pipe_leans.get(object.id.as_ref()?)?;
        (*model == object.model).then_some((*pitch, *roll))
    };
    let mut pitches: Vec<f64> = objects
        .iter()
        .map(|object| {
            // a water piece is tilted to the water surface of its reach
            if let Some(level) = object.id.as_ref().and_then(|id| water_levels.get(id)) {
                return level.pitch;
            }
            if let Some((pitch, _)) = lean_of(object) {
                return pitch;
            }
            object
                .id
                .as_ref()
                .and_then(|id| rail_track.levels.get(id).map(|level| (id, level)))
                // a bridge is a rigid model: always tilted with its profile
                .filter(|(id, _)| PITCH_PIECES || rail_track.deck_offsets.contains_key(*id))
                .map_or(0.0, |(id, level)| {
                    deck_pitch(level.grade, rail_track.turned.contains(id))
                })
        })
        .collect();
    // a water piece leans to the side as its ground does, and a pipe that lies across its model as its bed does
    let mut rolls: Vec<f64> = objects
        .iter()
        .map(|object| {
            let level = object.id.as_ref().and_then(|id| water_levels.get(id));
            level.map_or_else(
                || lean_of(object).map_or(0.0, |(_, roll)| roll),
                |level| roll_of_bank(level.pitch, level.bank),
            )
        })
        .collect();
    // the user's models are turned as their entries say
    for ((pitch, roll), tilt) in pitches
        .iter_mut()
        .zip(&mut rolls)
        .skip(placed_at)
        .zip(&placed_edits.tilts)
    {
        (*pitch, *roll) = *tilt;
    }

    warnings.extend(water_warnings);
    warnings.extend(placed_edits.warnings);
    warnings.extend(unread_for_tilts);
    if rail_turned_off && has_railway(osm_data.as_deref(), &frame)? {
        warnings.push(
            "the map has railways and they are not built: they are turned off in the project (`[rail] build = false`)"
                .to_owned(),
        );
    }
    if water_turned_off && has_water(osm_data.as_deref(), &frame)? {
        warnings.push(
            "the map has water and it is not built: it is turned off in the project (`[water] build = false`)"
                .to_owned(),
        );
    }
    let with_water = stages.water && !water_turned_off;
    if with_water
        && project.roads.height_solve == HeightSolve::Grid
        && has_water(osm_data.as_deref(), &frame)?
    {
        warnings.push(
            "the experimental `height_solve = \"grid\"` is not fitted to the water: roads may lie wrong beside it; use \
             \"joints\", or turn the water off (`[water] build = false`)"
                .to_owned(),
        );
    }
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
    // the edits wait in their file when no building can take them: the stage is off, or the map has no OpenStreetMap
    // data to build one of
    if prepared.is_none() && (!building_edits.is_empty() || !wanted.is_empty()) {
        let what = format!(
            "{} edit(s) of buildings and {} wanted building(s)",
            building_edits.len(),
            wanted.len()
        );
        if buildings_switch {
            warnings.push(format!(
                "{what} wait: the map has no OpenStreetMap data to build them of"
            ));
        } else {
            warnings.push(format!("{what} wait until buildings are built"));
        }
    }
    if !stages.vegetation && !tree_edits.is_empty() {
        warnings.push(format!(
            "{} edit(s) of trees wait until the vegetation is built",
            tree_edits.len()
        ));
    }
    let forest_stage = stages.vegetation && stages.forest_objects;
    if !forest_stage && !forest_edits.is_empty() {
        warnings.push(format!(
            "{} edit(s) of forest objects wait until forest objects are built",
            forest_edits.len()
        ));
    }
    let cross_stage = stages.crosses;
    if !cross_stage && !cross_edits.is_empty() {
        warnings.push(format!(
            "{} edit(s) of crosses wait until crosses are built",
            cross_edits.len()
        ));
    }
    let rock_stage = stages.vegetation && stages.rocks;
    if !rock_stage && !rock_edits.is_empty() {
        warnings.push(format!(
            "{} edit(s) of rocks wait until rocks are built",
            rock_edits.len()
        ));
    }
    warnings.extend(plant_inputs.warning);
    let skipped = skipped_lots + skipped_lot_rings;
    if skipped > 0 {
        warnings.push(format!(
            "{skipped} OpenStreetMap lot ring(s) were skipped: the extract cuts them, they lack nodes, have fewer \
             than three corners or a point that cannot be projected; they get no surface"
        ));
    }
    let mut forest_objects: Option<ForestObjects> = None;
    let mut rocks: Option<(EditedRocks, RockReport)> = None;
    // the crosses of the map: on the finished terrain, and before the plants and the rocks, which keep off them
    let mut crosses: Option<CrossBuilt> = None;
    // (a map that lost its last cross still has the ones the user moved)
    if cross_stage
        && let Some(data) =
            (osm_data.as_deref()).filter(|data| mapped(data) || !cross_edits.is_empty())
    {
        stop.check()?;
        // the stage keeps off what is on the map; with nothing built there it keeps off nothing
        let nothing = Surroundings::default();
        // the models are the game's: without them no cross is built, and the build says so once. They are looked for
        // where the build checks and takes them, in the client
        let found = installed(&tools.binarize.dayz);
        let models = match found {
            Ok((models, listing)) => {
                warnings.extend(listing);
                models
            }
            Err(error) => {
                warnings.push(format!(
                    "the models of the crosses are not looked for: {error}"
                ));
                Models::default()
            }
        };
        if models != Models::ALL {
            let missing = missing(models);
            warnings.push(format!(
                "no {} are built: the DayZ install does not have all of {} (set DAYZ or Settings, External tools)",
                match (models.summit, models.wayside) {
                    (false, false) => "crosses",
                    (false, true) => "summit crosses",
                    _ => "wayside crosses and shrines",
                },
                missing.join(", ")
            ));
        }
        // an edit that needs such a model stays in its file, or it would put the model into the world all the same
        let (waiting, cross_edits): (Vec<_>, Vec<_>) =
            (cross_edits.iter().cloned()).partition(|edit| needs_missing(edit, models));
        if !waiting.is_empty() {
            warnings.push(format!(
                "{} edit(s) of crosses wait until their models are installed",
                waiting.len()
            ));
        }
        let stage = CrossStage {
            project,
            osm: Some(data),
            frame: &frame,
            heightmap: &heightmap,
            surroundings: around.as_ref().unwrap_or(&nothing),
            edits: &cross_edits,
            stones: rock_stage && project.rocks.density > 0.0,
            models,
        };
        progress("Placing the crosses");
        let built = stage.build();
        // what stands keeps the plants and the rocks of our stages off it
        if let Some(around) = around.as_mut() {
            around.kept.extend(built.kept.iter().cloned());
        }
        orphans.extend(built.edited.orphans.iter().cloned());
        edited += built
            .edited
            .applied
            .iter()
            .filter(|id| new_ids.contains(id))
            .count();
        crosses = Some(built);
    }
    // what painting the paths came to, for the figures of the build
    let painting;
    let (ground, planted) = {
        let _span = tracing::debug_span!("stage.paint_surfaces").entered();
        // the vegetation stage: the ground under the trees, before the lots, the paths, the user's ground edits and the
        // road beds are painted over it
        let planted = if let Some(around) = around.filter(|_| stages.vegetation) {
            stop.check()?;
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
            stop.check()?;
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
            stop.check()?;
            let tree_line_m = ground.tree_line.map(|(line, _)| line);
            warnings.extend(map_warnings(project, &heightmap, tree_line_m));
            warnings.extend(tree_cover_warning(project, &heightmap, tree_line_m));
            if project.sources.tree_cover.is_empty()
                && project.vegetation.density > 0.0
                && ground.forest.has_forest()
            {
                progress(
                    "No tree cover file is listed: the forest density is random (`naves treecover fetch` gets the data)",
                );
            }
            Some((around, ground))
        } else {
            None
        };

        // the railways' beds first: a lot's own surface (a car park a line crosses) and the road beds are painted over
        // them, so a lot wins over a road and a road over a bed
        paint_rails(&mut surfaces, &rail_track.beds);
        paint_lots(&mut surfaces, &lots, &classes);
        painting = paint_paths_with(&mut surfaces, &features, &painted);
        if let Some(water) = water_surfaces.as_ref() {
            paint_under_water(&mut surfaces, &water.sheets, &heightmap);
        }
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
            Some((mut around, ground)) => {
                // on the finished ground and before the trees, which keep off what each object keeps free
                stop.check()?;
                if forest_stage {
                    progress("Placing the forest objects");
                    let mut found = place_forest_objects(&ForestObjectsInput {
                        project,
                        project_dir,
                        osm: osm_data.as_deref(),
                        frame: &frame,
                        ground: &ground,
                        surfaces: &surfaces,
                        surroundings: &around,
                        heightmap: &heightmap,
                        edits: &forest_edits,
                    })?;
                    around.kept.append(&mut found.edited.kept);
                    orphans.extend(found.edited.orphans.iter().cloned());
                    edited += found
                        .edited
                        .applied
                        .iter()
                        .filter(|id| new_ids.contains(id))
                        .count();
                    forest_objects = Some(found);
                }
                stop.check()?;
                // the big rocks before the trees, which keep off them
                let stage = RockStage {
                    project,
                    osm: osm_data.as_deref(),
                    frame: &frame,
                    ground: &ground,
                    surfaces: &surfaces,
                    heightmap: &heightmap,
                    edits: &rock_edits,
                    grass: match sources.osm.as_ref().filter(|_| rock_stage) {
                        Some(land) => Some(NaturalGrass::new(
                            project,
                            land,
                            heightmap.size,
                            f64::from(heightmap.cell_m),
                        )?),
                        None => None,
                    },
                };
                let big = rock_stage.then(|| {
                    progress("Placing the big rocks");
                    let big = stage.big(&around);
                    around.kept.extend(big_rock_shapes(&big));
                    big
                });
                stop.check()?;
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
                    under_rocks: &if rock_stage {
                        under_replaced_stones(&rock_edits, &heightmap)
                    } else {
                        Vec::new()
                    },
                    stop,
                })?;
                // the edits that found no tree are reported like those of the road objects
                orphans.extend(built.orphans.iter().cloned());
                // and the edits that took a tree count as applied
                edited += built
                    .applied
                    .iter()
                    .filter(|id| new_ids.contains(id))
                    .count();
                // the stones after the trees, between their trunks
                if let Some(big) = big {
                    progress("Placing the stones");
                    let small = stage.stones(&around, &built.feet);
                    let all = rock_stage::join(big, small);
                    orphans.extend(all.orphans.iter().cloned());
                    edited += all.applied.iter().filter(|id| new_ids.contains(id)).count();
                    let report = stage.report(&around, &all);
                    rocks = Some((all, report));
                }
                Some(built)
            }
            None => None,
        };
        (ground, planted)
    };

    stop.check()?;
    progress("Checking the roads");
    let (pieces, steep_paths, violations) = {
        let _span = tracing::debug_span!("stage.check_roads").entered();
        // where slabs carry a road over the river, it is driven as on the ground that was dug away under them, but not where
        // the user took a slab away
        let mut driven = std::borrow::Cow::Borrowed(&heightmap);
        let cell_m = f64::from(heightmap.cell_m);
        for (&vertex, &height) in &roads.under_aprons {
            if carrying.is_open(
                naves_core::water::openings::place_of(&heightmap, vertex),
                cell_m,
            ) {
                continue;
            }
            if let Some(h) = driven.to_mut().h.get_mut(vertex) {
                *h = height;
            }
        }
        let pieces =
            check_roads_on_terrain(&roads.net, &driven, &base, &side_slopes(&roads.net, &base));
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
        violations.retain(|v| v.rule != Rule::BridgeCulverted);
        if !culverts_told.is_empty() {
            violations.extend(culverts_told);
        }
        sort_violations(&mut violations);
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
        // and the water stage's own: the network, the levels and the beds (`waterway_uphill`, `lake_too_shallow`)
        if let Some(water) = roads
            .water
            .as_mut()
            .filter(|plan| !plan.findings.is_empty())
        {
            violations.append(&mut water.findings);
            sort_violations(&mut violations);
        }
        // and what the visible water found: the trough that does not close within the crest of its channel, and the
        // water wider than the pieces may cover within its own banks (water plan Task 6, ruling 13)
        if !water_findings.is_empty() {
            violations.append(&mut water_findings);
            sort_violations(&mut violations);
        }
        if let Some(found) = forest_objects.as_mut().filter(|f| !f.violations.is_empty()) {
            violations.append(&mut found.violations);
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
        // and the buildings' (design 6.10): what the build says of them, which its warnings do not say twice
        if !building_findings.is_empty() {
            violations.extend(building_findings.iter().cloned());
            sort_violations(&mut violations);
        }
        // what no real bridge can be: a deck end far above its ground, a road far below a deck, and a bridge that
        // is no road here (all only reported)
        let mut implausible = plausibility_findings(&roads, &rail_track.rails, &base);
        implausible.extend(naves_core::validate::painted_bridge_violations(
            &read.painted_bridges,
        ));
        if !implausible.is_empty() {
            violations.append(&mut implausible);
            sort_violations(&mut violations);
        }
        // a bank tie the height solve gave up: the road cannot come to the track's height there
        // the ties of a ford are told apart: a ford's road is in the water on purpose
        let fords = roads
            .water
            .as_ref()
            .map_or(&[][..], |plan| plan.fords.as_slice());
        let mut tie_findings = split_ford_findings(&roads.profiles.banks, fords, &mut violations);
        // the water that lies on the roads and the lots, as the build has made them
        if let Some(surfaces) = water_surfaces.as_ref() {
            let sheets = naves_core::water::wet::Sheets::of(&surfaces.sheets);
            tie_findings.extend(wet_findings(&roads, &rail_track, &sheets, &heightmap));
            tie_findings.append(&mut left_out_water);
            tie_findings.append(&mut closed_water);
            drop_piped(&mut violations, &led.rows, &led.left);
            tie_findings.extend(unlaid_violations(&led.left, &violations));
            tie_findings.extend(hanging_lake_findings(
                &roads,
                &surfaces.sheets,
                &heightmap,
                &violations,
                progress,
            ));
        }
        // a map without water keeps the report and the log it had
        if roads.water.is_some() {
            tie_findings.extend(bridge_end_findings(
                &roads,
                &carrying.spans,
                &heightmap,
                progress,
            ));
        }
        if !tie_findings.is_empty() {
            violations.append(&mut tie_findings);
            sort_violations(&mut violations);
        }
        // the corridor step's own findings (spec 5.5, plan Task 15): the runs it can explain and the ones it cannot, what
        // it cut out of a railway's bed, and a moved road whose cut or fill is large
        if let Some(report) = corridor.as_mut() {
            // a platform that is not placed is a cause the step knows, and the platforms are laid after it ran (plan Task 16)
            report.unplaced_platforms = rail_track.platform_dropped.iter().cloned().collect();
        }
        let report = corridor.as_ref();
        let mut corridor_findings = clearance_findings(
            &rail_track.clearance,
            report,
            &rail_track.on_road_runs,
            &rail_track.rails,
        );
        corridor_findings.extend(dropped_findings(report));
        corridor_findings.extend(trackbed_findings(report));
        corridor_findings.extend(in_water_findings(report));
        corridor_findings.extend(knot_findings(report));
        corridor_findings.extend(water_conflict_findings(report));
        corridor_findings.extend(earthwork_findings(report, &pieces, &roads.net.roads));
        if let Some(plan) = roads.water.as_ref() {
            let ground = roads.conformed.as_ref().unwrap_or(&empty);
            corridor_findings.extend(moved_channel_findings(
                &plan.moved_by_corridor,
                &|(x, y)| {
                    f64::from(base.sample(x, y).height)
                        - f64::from(ground.heightmap.sample(x, y).height)
                },
            ));
        }
        if !corridor_findings.is_empty() {
            violations.append(&mut corridor_findings);
            sort_violations(&mut violations);
        }
        // a run of pieces on a road that the corridor step explains is that exception, not a `rail_piece_on_road`
        let mut on_road = rail_track.on_road_findings(report);
        if !on_road.is_empty() {
            rail_track.violations.append(&mut on_road);
            sort_violations(&mut rail_track.violations);
        }
        if !rail_track.violations.is_empty()
            || !rail_track.platform_violations.is_empty()
            || !rail_track.point_violations.is_empty()
        {
            violations.append(&mut rail_track.violations);
            violations.append(&mut rail_track.platform_violations);
            violations.append(&mut rail_track.point_violations);
            sort_violations(&mut violations);
        }
        let found = roads.conformed.as_ref().map_or_else(Vec::new, |conformed| {
            rail_bed_violations(
                &RailCheck {
                    beds: &rail_beds,
                    ids: &rail_ids,
                    net: &roads.net,
                    road_strips: &roads.profiles.strips,
                    base: &base,
                    shaped: &conformed.heightmap,
                },
                &violations,
            )
        });
        if !found.is_empty() {
            violations.extend(found);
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
        (pieces, steep_paths, violations)
    };
    let osm = match copy.as_ref() {
        Some((data, manifest)) => {
            Some(summarize(data, manifest, &frame).map_err(HeightmapError::from)?)
        }
        None => None,
    };
    if let Some(catalog) = roads.catalog.as_ref() {
        // with the rail or the water stage off no model of it is used: a missing or damaged archive of it is no
        // concern of the build; nor is the grey set of the 7 m road where no grey pieces are chosen for the
        // small streets (`StreetPieces::has_grey`), except for a piece of it that the user placed: a warning about that
        // one stays, and where the archive does not hold it, which the catalog tells of the brown piece of its shape
        // as a matter of grey roads, the user is told that their piece is missing
        let grey_set = format!("{SAKHAL_PARTS_PREFIX}{GREY_PREFIX}");
        let brown_set = format!("{PARTS_PREFIX}{}", Family::Asf3.prefix());
        let placed_grey: BTreeSet<String> = objects
            .iter()
            .map(|object| model_key(&object.model))
            .filter(|key| key.starts_with(SAKHAL_PARTS_PREFIX))
            .collect();
        warnings.extend(placed_grey.iter().filter_map(|key| {
            let shape = key.strip_prefix(&grey_set)?;
            let alone = format!("{brown_set}{shape}{NO_GREY_PIECE_WARNING}");
            let told = |what: &str| catalog.warnings().iter().any(|w| w.contains(what));
            // a damaged piece is named itself
            let missing = told(&alone) && !told(key);
            missing.then(|| {
                format!(
                    "{GREY_PIECE_WARNING}{key}, which you placed by hand, is missing in the game's archive \
                     sakhal/addons/structures_sakhal.pbo"
                )
            })
        }));
        warnings.extend(
            catalog
                .warnings()
                .iter()
                .filter(|w| stages.rail || !crate::catalog_read::is_rail_warning(w))
                .filter(|w| stages.water || !crate::catalog_read::is_water_warning(w))
                .filter(|w| {
                    (stages.small_streets && stages.street_pieces.has_grey())
                        || !crate::catalog_read::is_grey_warning(w)
                        || placed_grey.iter().any(|key| w.contains(key.as_str()))
                })
                .cloned(),
        );
    }
    warnings.extend(roads.net.warnings.iter().cloned());
    warnings.extend(unfitted);
    // an object edit on a stretch the corridor step moved keeps its id, and its slot may name another piece now (spec 5.4):
    // once per moved stretch that has one
    if let Some(corridor) = corridor.as_ref() {
        let edited: BTreeSet<&str> = overrides
            .edits
            .iter()
            .chain(&last_edits)
            .map(|edit| edit.id.feature.as_str())
            .collect();
        for moved in &corridor.moved {
            if edited.contains(moved.id.as_str()) {
                warnings.push(format!(
                    "the {} {} was moved {:.1} m aside to make room in a corridor: the objects on it keep their ids, and \
                     their slots may now name other pieces",
                    crate::corridor_stage::kind_name_of(moved.kind),
                    moved.id,
                    moved.sideways_m
                ));
            }
        }
    }
    if let Some(built) = planted.as_ref() {
        warnings.extend(built.warnings.iter().cloned());
    }
    let stats = statistics(&roads, &pieces, &steep_paths, painting);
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
        replaced_bridges: placed_edits.bridges.len(),
        edited,
        outside,
        broken,
    };
    let mut footprints = footprints(&objects, &spans, roads.catalog.as_ref());
    // the buildings have their own outline: the catalogue of the road pieces knows no house
    if let Some(stage) = buildings.as_ref() {
        for (outline, building) in footprints
            .iter_mut()
            .skip(buildings_at)
            .zip(&stage.buildings)
        {
            outline.clone_from(&building.outline);
        }
    }
    let (forestry, forestry_report) = match forest_objects {
        Some(found) => (found.edited.objects, Some(found.report)),
        None => (Leaning::default(), None),
    };
    footprints.extend(forest_footprints(&forestry, roads.catalog.as_ref()));
    let (rocks, rock_report) = match rocks {
        Some((found, report)) => (found.objects, Some(report)),
        None => (Leaning::default(), None),
    };
    // a map without a cross of its own has no section for them: the report is the one of a build without the stage
    let (crosses, cross_report) = match crosses {
        Some(found) if !found.report.is_empty() => (found.objects, Some(found.report)),
        Some(found) => (found.objects, None),
        None => (Leaning::default(), None),
    };
    let used_tree_cover = planted
        .as_ref()
        .map_or_else(Vec::new, |_| listed_tree_cover.clone());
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
        pitches,
        rolls,
        bridge_entries,
        footprints,
        features,
        pieces,
        violations,
        stats,
        changed_roads,
        junctions: JunctionCounts::of(&roads.net),
        line_fit: naves_core::roadline::measure(&roads.net, &roads.graph),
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
        rail,
        corridor,
        fit_memo: roads.fit_memo,
        forestry,
        forestry_report,
        rocks,
        rock_report,
        crosses,
        cross_report,
        vegetation,
        vegetation_heights,
        surroundings,
        road_graph,
        water_built,
        vegetation_tilts,
        vegetation_report,
        water_report,
        wires,
        power_report,
        buildings,
        building_report,
    })
}

/// What [`place_forest_objects`] reads.
struct ForestObjectsInput<'a> {
    project: &'a Project,
    project_dir: &'a Path,
    osm: Option<&'a OsmData>,
    frame: &'a MapGeo,
    ground: &'a VegetationGround,
    surfaces: &'a SurfaceGrid,
    surroundings: &'a Surroundings,
    heightmap: &'a Heightmap,
    edits: &'a [PinnedEdit],
}

/// What the forest object stage and the user's edits of its objects came to.
struct ForestObjects {
    edited: EditedForest,
    report: ForestryReport,
    violations: Vec<Violation>,
}

/// The forest objects of the map with the user's edits (forest objects design 5.1). The conifer stands are those of
/// the species the vegetation draws from.
fn place_forest_objects(input: &ForestObjectsInput<'_>) -> Result<ForestObjects, BuildError> {
    let _span = tracing::debug_span!("stage.forest_objects").entered();
    let named_tags = project_tags(input.project_dir)?;
    // (the radii only matter for the belt's plants)
    let (tags, _) = split_belt(&named_tags, &BTreeMap::new(), input.project.climate);
    // the share of conifers looks up the models that a `[[fill]]` names
    let named = fills_with_backslashes(input.project);
    let floor = FloorInput {
        project: &named,
        forest: &input.ground.forest,
        bands: &input.ground.bands,
        heightmap: input.heightmap,
        tags: &tags,
        named_tags: &named_tags,
    };
    let share = conifer_shares(&floor);
    let mut built = forestry::build(&ForestryInput {
        project: input.project,
        osm: input.osm,
        frame: input.frame,
        forest: &input.ground.forest,
        bands: &input.ground.bands,
        earth: &input.ground.earth,
        surfaces: input.surfaces,
        surroundings: input.surroundings,
        heightmap: input.heightmap,
        conifer_share: &share,
    });
    let edited = apply_forest_edits(&mut built, input.edits, input.heightmap);
    // after the edits: a left out object that has one is built and no finding
    let violations = built.left_out.iter().map(LeftOut::violation).collect();
    Ok(ForestObjects {
        edited,
        report: built.report,
        violations,
    })
}

/// The outline of every forest object in map metres, in their order: the box of its model, else (a model in place of
/// one) what [`footprints`] gives.
fn forest_footprints(forestry: &Leaning, catalog: Option<&PieceCatalog>) -> Vec<Vec<(f64, f64)>> {
    forestry
        .objects
        .iter()
        .flat_map(|object| match forest_model(&object.model) {
            Some(model) => vec![
                model
                    .shape
                    .outline((object.x, object.y), object.yaw, object.scale)
                    .to_vec(),
            ],
            None => footprints(std::slice::from_ref(object), &[], catalog),
        })
        .collect()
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
        || narrow(heightmap.sample_game(pole.at.0, pole.at.1)),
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
        let outline = catalog.and_then(|c| {
            if has_own_origin(catalog, preset_of(object), &object.model) {
                c.footprint(&object.model)
            } else {
                c.placed_footprint(&object.model)
            }
        });
        let Some(outline) = outline else {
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
    let ids = |earthwork: bool| {
        let own = graph.stretches.iter();
        own.filter(move |s| s.earthwork == earthwork)
            .map(|s| s.id.as_str())
    };
    // the slots name a part of a road (`<id>/look1`) by the id of the road, which no stretch may have any more
    let road = |id| naves_core::roadnet::slot_stretch_ids(id);
    let shaped: BTreeSet<&str> = ids(true).flat_map(road).collect();
    let mut off: BTreeSet<&str> = ids(false).flat_map(road).collect();
    off.retain(|id| !shaped.contains(id));
    off.extend(ids(false));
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
    /// A road to the north that a deck 6 m long carries from y = 100 and two slabs side by side from y = 97.
    fn deck_and_apron() -> (Vec<BridgeSpan>, Vec<BridgeSpan>, naves_core::catalog::Slab) {
        let slab = naves_core::catalog::Slab {
            model: "slab.p3d".to_owned(),
            along: 3.0,
            across: 4.0,
            along_x: true,
            top: 0.1,
            thickness: 0.25,
        };
        let span = |from: f64, to: f64| BridgeSpan {
            stretch: "deck".to_owned(),
            first: (50.0, from, 10.0),
            second: (50.0, to, 10.0),
            shape: naves_core::catalog::PartShape::level(to - from, 0.25, 4.0),
            own_strips: vec![0],
        };
        (vec![span(100.0, 106.0)], vec![span(97.0, 100.0)], slab)
    }

    /// An edit of the slab `slot` of [`deck_and_apron`].
    fn slab_edit(slabs: &[(PlacedObject, f64, usize)], slot: usize, edit: Override) -> PinnedEdit {
        let object = &slabs[slot].0;
        PinnedEdit {
            id: object.id.clone().expect("a slab has an id"),
            generated_model: object.model.clone(),
            generated_at: (object.x, object.y),
            generated_yaw: object.yaw,
            edit,
        }
    }

    #[test]
    fn an_edited_slab_leaves_a_hole_that_is_told() {
        let (decks, aprons, slab) = deck_and_apron();
        let slabs = apron_objects(&aprons, &slab);
        assert_eq!(slabs.len(), 2);
        // the ground is dug 1 m deep all around
        let ground = Heightmap {
            size: 33,
            cell_m: 4.0,
            h: vec![9.0; 33 * 33],
        };
        let road = [RoadStrip {
            slots: vec![0],
            joints: vec![(50.0, 97.0, 10.0), (50.0, 106.0, 10.0)],
            bridge: vec![false],
            junction: vec![false],
            side_slope: vec![0.0],
            half_width: 4.0,
            rank: 0,
        }];
        let after = |edits: Vec<PinnedEdit>| {
            let laid = slabs.iter().map(|(o, h, _)| (o.clone(), *h)).collect();
            let last = edit_laid_last(laid, edits, &ground);
            assert_eq!(last.orphans.len(), 0);
            let placed: Vec<PlacedObject> = last.placed.iter().map(|(o, _)| o.clone()).collect();
            let carrying = Carrying::of(&aprons, &slab, &slabs, &placed);
            let mut spans = decks.clone();
            spans.extend(carrying.spans.iter().cloned());
            let holes = naves_core::bridge_ends::end_holes(
                &road,
                &spans,
                &|p| ground.sample_game(p.0, p.1),
                1.0,
            );
            let open: f64 = holes.iter().map(|hole| hole.area_m2).sum();
            (last, carrying, open)
        };
        let (last, carrying, open) = after(Vec::new());
        assert_eq!((last.placed.len(), last.applied.len()), (2, 0));
        assert_eq!(carrying.spans, aprons);
        assert!(carrying.gaps.is_empty() && open < 1e-9, "{open}");

        // one of the two is gone: half of the road before the deck has nothing under it
        let (last, carrying, open) = after(vec![slab_edit(&slabs, 0, Override::Deleted)]);
        assert_eq!((last.placed.len(), last.applied.len()), (1, 1));
        assert!((open - 12.0).abs() < 1.0, "{open}");
        let (gone, left) = (&slabs[0].0, &slabs[1].0);
        assert!(
            carrying.is_open((gone.x, gone.y), 0.5) && !carrying.is_open((left.x, left.y), 0.5)
        );

        // turned to lie along the road again and pushed a little it still carries most of it, at its height
        let nudged = Override::Moved {
            x: gone.x,
            y: gone.y - 0.5,
            yaw: gone.yaw + std::f64::consts::PI,
        };
        let (last, carrying, open) = after(vec![slab_edit(&slabs, 0, nudged)]);
        assert_eq!(last.placed.len(), 2);
        assert!((last.placed[0].1 - slabs[0].1).abs() < 1e-9);
        assert!(
            carrying.gaps.is_empty() && (open - 2.0).abs() < 0.7,
            "{open}"
        );

        // far away, and as another model, it carries nothing here
        let away = Override::Moved {
            x: gone.x + 20.0,
            y: gone.y,
            yaw: gone.yaw,
        };
        let other = Override::Replaced {
            model: "other.p3d".to_owned(),
        };
        for edit in [away, other] {
            let (last, carrying, open) = after(vec![slab_edit(&slabs, 0, edit)]);
            assert_eq!((last.placed.len(), carrying.gaps.len()), (2, 1));
            assert!((open - 12.0).abs() < 1.0, "{open}");
        }
    }

    #[test]
    fn a_closed_river_is_told_with_the_pipes_that_are_left() {
        let closed = [naves_core::water::openings::Closed {
            reach: "7#0".to_owned(),
            from_m: 10.0,
            to_m: 20.0,
            at: (50.0, 50.0),
        }];
        let pipe = PlacedObject {
            id: Some("culvert/mouth/7#0/0".parse().expect("an id")),
            model: "pipe.p3d".to_owned(),
            x: 50.0,
            y: 56.0,
            yaw: 0.0,
            scale: 1.0,
        };
        let told =
            |placed: &[PlacedObject]| closed_water_findings(&closed, placed)[0].message.clone();
        assert!(
            told(std::slice::from_ref(&pipe))
                .ends_with("it runs through the ground in a pipe there")
        );
        assert!(told(&[]).ends_with("it stops and goes on behind that"));
        // a row of pipes under a road leads the river on only where it lies on the closed stretch itself
        let under_road = |y: f64| PlacedObject {
            id: Some("culvert/20:1-2/0".parse().expect("an id")),
            y,
            ..pipe.clone()
        };
        assert!(told(&[under_road(53.0)]).ends_with("it runs through the ground in a pipe there"));
        assert!(told(&[under_road(56.0)]).ends_with("it stops and goes on behind that"));
    }

    #[test]
    fn an_unexplained_run_against_water_is_a_road_or_rail_water_conflict() {
        use naves_core::corridor::{Kind, Run};
        let run = |a, b| Run {
            a,
            b,
            at: (10.0, 20.0),
            length_m: 30.0,
            from_m: 0.0,
            to_m: 30.0,
            gap_m: 1.0,
            short_m: 2.5,
            summed_m2: 75.0,
        };
        let report = crate::corridor_stage::CorridorReport {
            ids: vec![
                (Kind::Rail, "7:1-2".to_owned()),
                (Kind::Road, "8:3-4".to_owned()),
                (Kind::Water, "9#0".to_owned()),
            ],
            unexplained_water: vec![run(0, 2), run(1, 2), run(0, 1)],
            ..crate::corridor_stage::CorridorReport::default()
        };
        let found = water_conflict_findings(Some(&report));
        let rules: Vec<Rule> = found.iter().map(|v| v.rule).collect();
        assert_eq!(rules, [Rule::RailWaterConflict, Rule::RoadWaterConflict]);
        assert!(found[1].message.contains("8:3-4") && found[1].message.contains("9#0"));
        assert!(found.iter().all(|v| v.rule.is_build_only()));
    }

    #[test]
    fn a_road_cut_out_of_a_channel_is_not_said_to_lie_in_a_railway_bed() {
        use naves_core::corridor::{Dropped, Kind};
        let cut = |id: &str, beside: &str| Dropped {
            id: id.to_owned(),
            beside: beside.to_owned(),
            from: 0.0,
            to: 36.0,
            length_m: 36.0,
        };
        let report = crate::corridor_stage::CorridorReport {
            ids: vec![
                (Kind::Rail, "7:1-2".to_owned()),
                (Kind::Water, "9#0".to_owned()),
            ],
            dropped: vec![cut("8:3-4", "7:1-2"), cut("8:5-6", "9#0")],
            ..crate::corridor_stage::CorridorReport::default()
        };
        let found = dropped_findings(Some(&report));
        assert!(found[0].message.contains("bed of railway stretch 7:1-2"));
        assert!(found[0].message.contains("from the track"));
        assert!(
            found[1].message.contains("channel of the waterway 9#0"),
            "{}",
            found[1].message
        );
        assert!(!found[1].message.contains("railway"));
        assert!(!found[1].message.contains("track"));
    }

    #[test]
    fn a_river_bridge_that_was_planned_and_not_laid_is_told() {
        use naves_core::water::crossings::{CrossingKind, WaterCrossing};
        let crossing = WaterCrossing {
            line: "1:1-2".to_string(),
            rail: false,
            reach: "2#0".to_string(),
            at: (10.0, 20.0),
            along_m: 30.0,
            angle_deg: 90.0,
            kind: CrossingKind::Bridge { added: true },
        };
        let crossings = [crossing];
        let found = causeway_findings(&crossings, &[], &|_| false);
        assert_eq!(found.len(), 1);
        assert!(found[0].message.contains("could not be laid"), "{found:?}");
        assert_eq!(causeway_findings(&crossings, &[], &|_| true).len(), 0);
    }

    /// A river from west to east at y = 200 and a road across it on level ground, as the water stage reads them.
    fn river_and_road() -> (WaterPlan, RoadGraph, Heightmap) {
        let feature =
            |way: i64, kind: naves_core::features::FeatureKind, points: [(i64, (f64, f64)); 2]| {
                Feature {
                    id: format!("osm/way/{way}/0"),
                    way_id: way,
                    source: naves_core::features::Source::Osm,
                    kind,
                    points: points.iter().map(|p| p.1).collect(),
                    nodes: points.iter().map(|p| p.0).collect(),
                }
            };
        let base = Heightmap {
            size: 200,
            cell_m: 2.0,
            h: vec![100.0; 200 * 200],
        };
        let river = feature(
            1,
            naves_core::features::FeatureKind::Waterway {
                class: naves_core::corridor::WaterClass::River,
                width_m: None,
                culvert: false,
                tunnel: false,
                intermittent: false,
            },
            [(11, (20.0, 200.0)), (12, (380.0, 200.0))],
        );
        let road = feature(
            2,
            naves_core::features::classify(&fixture_tags(&[("highway", "tertiary")]))
                .expect("a road"),
            [(21, (200.0, 120.0)), (22, (200.0, 280.0))],
        );
        let network = naves_core::water::network::flow_network(&[river], &[], &base).0;
        let catalog = naves_core::catalog::testing::synthetic_catalog();
        let plan = water_plan(
            WaterIn {
                drawn: network.clone(),
                spurs: SpurMoves::default(),
                network: network.clone(),
                findings: Vec::new(),
                lake_depth_m: 3.0,
                features: Vec::new(),
                ford_ways: BTreeSet::new(),
            },
            (&network, network.clone()),
            &base,
            &catalog,
            &|_| {},
        );
        (plan, naves_core::roadnet::build_graph(&[road]), base)
    }

    /// A road on one side of the river and a track on the other, both beside it for its whole length: only the runs of the
    /// reach that lie in a pipe are no water to them.
    #[test]
    fn a_road_and_a_track_beside_the_piped_run_of_a_reach_are_not_held_to_it() {
        let (mut plan, _, _) = river_and_road();
        let line = |id: i64, tags: &[(&str, &str)], y: f64| Feature {
            id: format!("osm/way/{id}/0"),
            way_id: id,
            source: naves_core::features::Source::Osm,
            kind: naves_core::features::classify(&fixture_tags(tags)).expect("a line"),
            points: vec![(40.0, y), (360.0, y)],
            nodes: vec![id * 10, id * 10 + 1],
        };
        let graph = naves_core::roadnet::build_graph(&[line(3, &[("highway", "tertiary")], 214.0)]);
        let (_, rails) = split_rails(&naves_core::roadnet::build_graph(&[line(
            4,
            &[("railway", "rail")],
            186.0,
        )]));
        let track = RailTrack {
            rails,
            strips: vec![RoadStrip {
                slots: vec![0],
                joints: vec![(40.0, 186.0, 90.0), (360.0, 186.0, 90.0)],
                bridge: Vec::new(),
                junction: Vec::new(),
                side_slope: Vec::new(),
                half_width: 2.5,
                rank: naves_core::profile::RAIL_RANK,
            }],
            ..RailTrack::default()
        };
        let catalog = naves_core::catalog::testing::synthetic_catalog();
        let one = |_: &naves_core::roadnet::Stretch| 1;
        let places = |plan: &WaterPlan| {
            let ties = water_pair_ties(
                &graph,
                &naves_core::roadnet::Rails::default(),
                plan,
                &catalog,
                &one,
                Vec::new(),
            );
            let told = rail_beside_water_findings(&track, plan, &catalog, &one);
            (
                ties.iter().map(|tie| tie.at_a.0).collect::<Vec<_>>(),
                told.iter().map(|found| found.at.0).collect::<Vec<_>>(),
            )
        };
        let (ties, told) = places(&plan);
        assert!(ties.iter().any(|x| *x < 100.0), "{ties:?}");
        assert_eq!(told.len(), 1, "{told:?}");

        // the first half of the reach (from x = 20 to 200) runs in a pipe: the road beside the open half keeps its tie
        plan.network.reaches[0].culverts = vec![(0.0, 0.5)];
        let (ties, told) = places(&plan);
        assert!(!ties.is_empty() && !told.is_empty(), "{ties:?} {told:?}");
        assert!(
            ties.iter().chain(&told).all(|x| *x > 199.0),
            "{ties:?} {told:?}"
        );

        plan.network.reaches[0].culverts = vec![(0.0, 1.0)];
        let (ties, told) = places(&plan);
        assert!(ties.is_empty() && told.is_empty(), "{ties:?} {told:?}");
    }

    /// A stream drawn over a spur: the plan builds it round the spur, what follows the water sees it moved from where
    /// it is drawn, so do the lines under the bridges, and nothing of it is the corridor step's move.
    #[test]
    fn a_stream_moved_off_a_spur_is_moved_for_every_reader_but_the_corridor_step() {
        let size = 101_u16;
        let mut h = Vec::new();
        for row in 0..size {
            for col in 0..size {
                let (x, y) = (f64::from(col) * 4.0, f64::from(row) * 4.0);
                let spur = 15.0 * (1.0 - ((x - 200.0) / 40.0).hypot((y - 200.0) / 14.0)).max(0.0);
                #[expect(clippy::cast_possible_truncation, reason = "test heights")]
                h.push((100.0 - 0.01 * x + spur) as f32);
            }
        }
        let base = Heightmap {
            size: u32::from(size),
            cell_m: 4.0,
            h,
        };
        let drawn_line = vec![(20.0, 200.0), (380.0, 200.0)];
        let stream = Feature {
            id: "osm/way/1/0".to_owned(),
            way_id: 1,
            source: naves_core::features::Source::Osm,
            kind: naves_core::features::FeatureKind::Waterway {
                class: naves_core::corridor::WaterClass::Stream,
                width_m: None,
                culvert: false,
                tunnel: false,
                intermittent: false,
            },
            points: drawn_line.clone(),
            nodes: vec![11, 12],
        };
        let drawn = naves_core::water::network::flow_network(&[stream], &[], &base).0;
        let (network, spurs) = off_spurs(&drawn, &[], &BTreeSet::new(), &base);
        assert_eq!(spurs.reaches, 1, "{spurs:?}");
        let input = WaterIn {
            network,
            drawn,
            spurs,
            findings: Vec::new(),
            lake_depth_m: 3.0,
            features: Vec::new(),
            ford_ways: BTreeSet::new(),
        };
        let under = [WaterLine {
            way: 1,
            kind: naves_core::features::WaterKind::Stream,
            points: drawn_line.clone(),
            width_m: None,
            intermittent: false,
        }];
        let built = lines_off_spurs(&under, &input);
        assert!(
            built[0].points.iter().any(|p| (p.1 - 200.0).abs() > 6.0),
            "{built:?}"
        );
        let catalog = naves_core::catalog::testing::synthetic_catalog();
        let network = input.network.clone();
        let plan = water_plan(input, (&network, network.clone()), &base, &catalog, &|_| {});
        assert_eq!(plan.moved.len(), 1);
        assert_eq!(plan.moved[0].from, drawn_line);
        assert_eq!(plan.moved_by_corridor.len(), 0);
        assert_eq!(plan.spurs.reaches, 1);
    }

    #[test]
    fn a_crossing_with_no_deck_over_it_is_told_when_the_spans_are_taken() {
        use naves_core::water::crossings::{CrossingKind, WaterCrossing};
        let (mut plan, graph, _) = river_and_road();
        plan.crossings = vec![WaterCrossing {
            line: graph.stretches[0].id.clone(),
            rail: false,
            reach: plan.network.reaches[0].id.clone(),
            at: (200.0, 200.0),
            along_m: 180.0,
            angle_deg: 90.0,
            kind: CrossingKind::Bridge { added: true },
        }];
        plan.findings.clear();
        take_spans(
            &mut plan,
            &graph,
            &naves_core::roadnet::Rails::default(),
            &built_decks(&[], None),
            &[],
            &[],
            &[],
            2.0,
            &|_| {},
        );
        assert!(
            plan.findings
                .iter()
                .any(|f| f.rule == Rule::RoadOverWater && f.message.contains("could not be laid")),
            "{:?}",
            plan.findings
        );
    }

    /// The crossing is on one road, and the deck that lies over it was laid for the road that goes on into it: the
    /// spans are taken with what each line goes on in.
    #[test]
    fn a_deck_of_the_road_that_goes_on_into_a_line_covers_its_crossing() {
        use naves_core::water::crossings::{CrossingKind, WaterCrossing};
        let (mut plan, _, _) = river_and_road();
        let way = |id: i64, class: &str, points: [(i64, (f64, f64)); 2]| Feature {
            id: format!("osm/way/{id}/0"),
            way_id: id,
            source: naves_core::features::Source::Osm,
            kind: naves_core::features::classify(&fixture_tags(&[("highway", class)]))
                .expect("a road"),
            points: points.iter().map(|p| p.1).collect(),
            nodes: points.iter().map(|p| p.0).collect(),
        };
        let graph = naves_core::roadnet::build_graph(&[
            way(2, "tertiary", [(21, (200.0, 120.0)), (23, (200.0, 198.0))]),
            way(3, "secondary", [(23, (200.0, 198.0)), (22, (200.0, 280.0))]),
        ]);
        let line = |way: &str| {
            let found = graph.stretches.iter().find(|s| s.id.starts_with(way));
            found.expect("a stretch of each way").id.clone()
        };
        plan.crossings = vec![WaterCrossing {
            line: line("3:"),
            rail: false,
            reach: plan.network.reaches[0].id.clone(),
            at: (200.0, 200.0),
            along_m: 2.0,
            angle_deg: 90.0,
            kind: CrossingKind::Bridge { added: true },
        }];
        plan.findings.clear();
        let decks = Decks {
            road: vec![naves_core::water::bridges::Deck {
                stretch: line("2:"),
                a: (200.0, 170.0),
                b: (200.0, 230.0),
                width: 6.0,
            }],
            rail: Vec::new(),
        };
        take_spans(
            &mut plan,
            &graph,
            &naves_core::roadnet::Rails::default(),
            &decks,
            &[],
            &[],
            &[],
            2.0,
            &|_| {},
        );
        assert!(
            !plan
                .findings
                .iter()
                .any(|f| f.message.contains("could not be laid")),
            "{:?}",
            plan.findings
        );
    }

    #[test]
    fn a_deck_over_water_of_unknown_thickness_is_told() {
        let (plan, mut graph, _) = river_and_road();
        graph.stretches[0].bridge = true;
        graph.stretches[0].bridge_kind = Some(naves_core::bridgekind::BridgeKind::Model {
            model: "no such model".to_string(),
            count: 1,
        });
        let catalog = naves_core::catalog::testing::synthetic_catalog();
        let told = unknown_deck_findings(
            &graph,
            &naves_core::roadnet::Rails::default(),
            &plan.water(),
            &catalog,
        );
        assert_eq!(told.len(), 1, "{told:?}");
        assert_eq!(told[0].rule, Rule::WaterClearance);
    }

    use super::*;

    use std::time::Duration;

    #[test]
    fn a_ford_is_told_where_the_road_stays_dry_above_it() {
        assert!(ford_miss(0.8).unwrap().contains("0.80 m above"));
        assert!(ford_miss(0.2).is_none());
        // how deep the road goes in is measured on the water that is laid
        assert!(ford_miss(-1.2).is_none());
    }

    /// The tags of a fixture, as a way or a relation carries them.
    fn fixture_tags(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(key, value)| ((*key).to_string(), (*value).to_string()))
            .collect()
    }

    /// The carve of a 4 by 4 terrain whose only ring vertex (vertex 5) the carve left at `dug`, under a surface of 101 m, and
    /// the terrain a road or a track left at `final_height` there.
    fn ring_of_one(dug: f32, final_height: f32) -> Vec<Violation> {
        use naves_core::heightmap::Heightmap;
        let flat = |height: f32| Heightmap {
            size: 4,
            cell_m: 4.0,
            h: (0..16)
                .map(|k| if k == 5 { height } else { 100.0 })
                .collect(),
        };
        let carved = naves_core::water::beds::Carved {
            heightmap: flat(dug),
            held: vec![false; 16],
            narrow: BTreeMap::new(),
            cut_m3: 0.0,
            fill_m3: 0.0,
            strips: Vec::new(),
            ring: vec![(5, 101.0)],
            deep_cuts: 0,
            deepest_cut_m: 0.0,
            moved: BTreeMap::new(),
            deep_cut_waters: 0,
            deepest: Vec::new(),
        };
        let track = RoadStrip {
            slots: Vec::new(),
            joints: vec![(0.0, 4.0, 100.0), (12.0, 4.0, 100.0)],
            bridge: Vec::new(),
            junction: Vec::new(),
            side_slope: Vec::new(),
            half_width: 2.0,
            rank: naves_core::profile::RAIL_RANK,
        };
        // without a track beside it there is no finding: a road is told where water lies on it
        let none = ring_findings(&carved, &flat(final_height), &[], &BTreeSet::new());
        assert!(none.is_empty(), "{none:?}");
        ring_findings(&carved, &flat(final_height), &[track], &BTreeSet::new())
    }

    fn beside_excess(a: &str, x: f64, over_m: f64) -> naves_core::corridor::BankExcess {
        naves_core::corridor::BankExcess {
            at: (x, 0.0),
            a: a.to_owned(),
            b: String::new(),
            at_b: (x, 0.0),
            over_m,
            water: true,
            soft: true,
        }
    }

    #[test]
    fn a_road_that_hangs_over_its_bank_is_told_once_a_stretch() {
        // from 2 m on, at its highest place; one that stands low is measured on the water that is laid
        let found = water_beside_findings(&[
            beside_excess("1", 0.0, -0.5),
            beside_excess("1", 8.0, 2.5),
            beside_excess("1", 16.0, 3.0),
            beside_excess("2", 8.0, 1.9),
        ]);
        let told: Vec<(Rule, f64)> = found.iter().map(|v| (v.rule, v.at.0)).collect();
        assert_eq!(told, [(Rule::CorridorException, 16.0)], "{found:?}");
    }

    #[test]
    fn a_track_far_from_its_bank_is_told_above_and_below() {
        use naves_core::corridor::{Channel, Member, WaterBand, WaterClass};
        let lines = [Member::water(
            "r",
            vec![(0.0, 0.0), (100.0, 0.0)],
            [0, 0],
            Channel::of(WaterClass::Stream, None),
            WaterClass::Stream,
        )];
        let band = |x: f64| WaterBand {
            member: 0,
            at: (x, 0.0),
            along_m: x,
            floor: 100.0,
            ceiling: 103.0,
        };
        let height = |at: (f64, f64)| {
            Some(match at.0 {
                x if x < 10.0 => 99.0,
                x if x < 20.0 => 104.5,
                _ => 103.5,
            })
        };
        let found = rail_band_findings(&lines, &[band(0.0), band(16.0), band(24.0)], &height);
        let told: Vec<(Rule, f64)> = found.iter().map(|v| (v.rule, v.at.0)).collect();
        assert_eq!(
            told,
            [(Rule::CorridorException, 16.0), (Rule::RailInWater, 0.0)],
            "{found:?}"
        );
    }

    #[test]
    fn a_moved_channel_with_a_deep_cut_is_reported() {
        // the reach was moved 3 m aside over its second half only
        let reach = MovedReach {
            id: "1#0".to_owned(),
            way: 1,
            from: vec![(0.0, 0.0), (100.0, 0.0)],
            to: vec![(0.0, 0.0), (50.0, 0.0), (50.0, 3.0), (100.0, 3.0)],
            top_m: 4.2,
        };
        // 13 m deep where the water stayed, 7 m where it moved
        let cut = |at: (f64, f64)| if at.0 < 40.0 { 13.0 } else { 7.0 + at.0 / 1e4 };
        let found = moved_channel_findings(std::slice::from_ref(&reach), &cut);
        let [one] = found.as_slice() else {
            panic!("one finding: {found:?}");
        };
        assert_eq!(one.rule, Rule::CorridorEarthworkLarge);
        assert!(one.at.0 >= 50.0, "{one:?}");
        assert!(
            one.message.contains("1#0")
                && one.message.contains("7.0 m")
                && one.message.contains("3.0 m aside"),
            "{one:?}"
        );
        // shallow where it moved: nothing, however deep it is where it stayed
        let shallow = |at: (f64, f64)| if at.0 < 40.0 { 13.0 } else { 5.5 };
        let found = moved_channel_findings(std::slice::from_ref(&reach), &shallow);
        assert_eq!(found.len(), 0, "{found:?}");
    }

    #[test]
    fn the_ring_of_a_bank_is_the_roads_finding_only_where_a_road_lowered_it() {
        // a road or a track shaped the bank only where it lowered it: where the carve had already left the vertex under the
        // surface and the road raised it, the road did not make the bank low (review finding M4)
        let lowered = ring_of_one(102.0, 100.0);
        assert_eq!(lowered.len(), 1, "{lowered:?}");
        assert!(
            lowered
                .iter()
                .all(|v| v.message.contains("shaped the bank"))
        );
        let raised = ring_of_one(100.0, 100.5);
        assert!(raised.is_empty(), "{raised:?}");
        let untouched = ring_of_one(100.0, 100.0);
        assert!(untouched.is_empty(), "{untouched:?}");
    }

    #[test]
    fn the_water_obstacles_of_the_network_are_those_of_the_build() {
        // The flow network gives the corridor step the water areas to keep clear of, and the build gives it the same
        // ones: the margin of `WATER_AREA_MARGIN_M`, the ids `water-area-<i>` and the outlines of the areas, in the
        // order the areas come in (ruling F6). Until the build reads them from the network, this is what holds the two
        // in step.
        use naves_core::heightmap::{Heightmap, MapGeo};
        use naves_core::osm::land_from;
        use naves_core::water::network::flow_network;
        use naves_formats::osm::{Member, MemberType, Node, OsmData, Relation, Way};

        let project = naves_core::project::Project::new("Water", 47.55, 12.975, 1000.0);
        let frame = MapGeo::new(&project).expect("the fixture map projects");
        let mut data = OsmData::default();
        // two squares of water, the first a way and the second the outer ring of a multipolygon relation
        let corners = [
            (1, (100.0, 100.0)),
            (2, (160.0, 100.0)),
            (3, (160.0, 160.0)),
            (4, (100.0, 160.0)),
            (5, (300.0, 300.0)),
            (6, (380.0, 300.0)),
            (7, (380.0, 380.0)),
            (8, (300.0, 380.0)),
        ];
        for (id, (x, y)) in corners {
            let (lat, lon) = frame.to_geo(x, y).expect("the fixture place projects");
            data.nodes.insert(
                id,
                Node {
                    id,
                    lat,
                    lon,
                    tags: BTreeMap::new(),
                },
            );
        }
        for (id, nodes, tags) in [
            (
                10,
                vec![1, 2, 3, 4, 1],
                fixture_tags(&[("natural", "water")]),
            ),
            (11, vec![5, 6, 7, 8, 5], BTreeMap::new()),
        ] {
            data.ways.insert(id, Way { id, nodes, tags });
        }
        data.relations.insert(
            20,
            Relation {
                id: 20,
                members: vec![Member {
                    kind: MemberType::Way,
                    id: 11,
                    role: "outer".to_string(),
                }],
                tags: fixture_tags(&[("type", "multipolygon"), ("landuse", "reservoir")]),
            },
        );

        let window = frame.window(150.0).expect("the fixture window");
        let land = land_from(&data, window);
        let areas = naves_core::water::water_areas(&data, &frame);
        let base = Heightmap {
            size: 1,
            cell_m: 1.0,
            h: vec![0.0],
        };
        let network = flow_network(&[], &areas, &base).0;
        let of_the_network = network.obstacles();
        let of_the_build = water_areas(&land.polygons, &frame);
        assert_eq!(of_the_network.len(), 2, "{of_the_network:?}");
        assert_eq!(of_the_build.len(), 2, "{of_the_build:?}");
        assert_eq!(of_the_network, of_the_build);
        assert!(
            of_the_build
                .iter()
                .all(|area| (area.margin_m - naves_core::water::WATER_AREA_MARGIN_M).abs() < 1e-12),
            "{of_the_build:?}"
        );
    }

    #[test]
    fn a_knot_the_corridor_step_left_is_one_corridor_knot_finding() {
        let report = crate::corridor_stage::CorridorReport {
            knots: vec![(
                "591438390:1-2".to_owned(),
                naves_core::corridor::Fold {
                    at: (6048.6, 6549.9),
                    turn_deg: 458.0,
                },
            )],
            ..crate::corridor_stage::CorridorReport::default()
        };
        let found = knot_findings(Some(&report));
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].rule, Rule::CorridorKnot);
        assert_eq!(found[0].at, (6048.6, 6549.9));
        assert!(
            found[0].message.contains("591438390:1-2") && found[0].message.contains("458 degrees"),
            "{}",
            found[0].message
        );
        assert_eq!(knot_findings(None), Vec::new());
        assert_eq!(
            knot_findings(Some(&crate::corridor_stage::CorridorReport::default())),
            Vec::new()
        );
    }

    /// A clearance run of the railway stretch `stretch` beside the road `road`, worst at `at` over `length_m` metres.
    fn clearance_of(stretch: &str, road: &str, at: (f64, f64), length_m: f64) -> ClearanceRun {
        ClearanceRun {
            stretch: stretch.to_owned(),
            road: road.to_owned(),
            at,
            distance_m: 3.0,
            shortfall_m: 3.0,
            length_m,
            summed_m2: 3.0 * length_m,
            from_m: 0.0,
            to_m: length_m,
        }
    }

    /// A pose at `x`, `y` headed `heading` radians clockwise from north.
    fn pose(x: f64, y: f64, heading: f64) -> naves_core::roadfit::Pose {
        naves_core::roadfit::Pose { x, y, heading }
    }

    /// The track pieces of a straight line along x at `y` from x = 0 to 200, ten metres each, on the stretch `id`.
    fn track_chain(id: &str, y: f64) -> Vec<naves_core::roadplace::PlacedRoad> {
        let heading = std::f64::consts::FRAC_PI_2;
        (0..20_u32)
            .map(|k| {
                let x = f64::from(k) * 10.0;
                let mut piece = placed(id);
                piece.slot.index = k;
                piece.family = naves_core::catalog::Family::Rail;
                piece.model = "dz\\structures\\rail\\tracks\\rail_path.p3d".to_owned();
                piece.width = naves_core::rail::RAIL_BED_SINGLE_M;
                piece.origin = pose(x + 5.0, y, heading);
                piece.start = pose(x, y, heading);
                piece.end = pose(x + 10.0, y, heading);
                piece
            })
            .collect()
    }

    /// A flat ground with a road across a track at (100, 160): the road a bridge over the track where `road_bridge`, the
    /// track one over the road where `rail_bridge`.
    fn crossing_fixture(
        road_bridge: bool,
        rail_bridge: bool,
    ) -> (
        RoadGraph,
        naves_core::roadnet::Rails,
        PieceCatalog,
        Heightmap,
        Vec<Vec<naves_core::roadplace::PlacedRoad>>,
    ) {
        let road = naves_core::roadnet::Stretch {
            family: naves_core::catalog::Family::Asf3,
            bridge: road_bridge,
            layer: i8::from(road_bridge),
            points: vec![(0.0, 200.0), (200.0, 120.0)],
            ..plain_stretch("1:1-2", true)
        };
        let track = naves_core::roadnet::Stretch {
            family: naves_core::catalog::Family::Rail,
            bridge: rail_bridge,
            layer: i8::from(rail_bridge),
            points: vec![(0.0, 160.0), (200.0, 160.0)],
            ..plain_stretch("100:1-2", true)
        };
        (
            RoadGraph {
                stretches: vec![road],
                crossings: Vec::new(),
            },
            naves_core::roadnet::Rails {
                stretches: vec![track],
                ..naves_core::roadnet::Rails::default()
            },
            naves_core::catalog::testing::synthetic_catalog(),
            flat_ground(100.0),
            vec![track_chain("100:1-2", 160.0)],
        )
    }

    /// The height of the joint of `strips` nearest `at`, which is the road's where `road` is true and the track's else.
    fn height_at(strips: &[RoadStrip], at: (f64, f64), road: bool) -> f64 {
        let near = strips
            .iter()
            .filter(|strip| !strip.joints.is_empty())
            .flat_map(|strip| strip.joints.iter())
            .min_by(|left, right| {
                let away = |joint: &(f64, f64, f64)| (joint.0 - at.0).hypot(joint.1 - at.1);
                away(left).total_cmp(&away(right))
            });
        match near {
            Some(joint) => {
                assert!(
                    (joint.0 - at.0).hypot(joint.1 - at.1) < 30.0,
                    "{} joint within 30 m of {at:?}",
                    if road { "no road" } else { "no track" }
                );
                joint.2
            }
            None => panic!("no joint at all in {} strips", strips.len()),
        }
    }

    /// Pieces of track along the straight line from `from` to `to`, ten metres each, on the stretch `id`.
    fn rail_pieces(
        id: &str,
        from: (f64, f64),
        to: (f64, f64),
    ) -> Vec<naves_core::roadplace::PlacedRoad> {
        let (dx, dy) = (to.0 - from.0, to.1 - from.1);
        let heading = dx.atan2(dy);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a fixture's line over the ten metres of a piece, clamped to at least one"
        )]
        let count = ((dx.hypot(dy)) / 10.0).round().max(1.0) as u32;
        (0..count)
            .map(|k| {
                let at = |t: f64| (from.0 + dx * t, from.1 + dy * t);
                let first = f64::from(k) / f64::from(count);
                let last = f64::from(k + 1) / f64::from(count);
                let (start, end) = (at(first), at(last));
                let mut piece = placed(id);
                piece.slot.index = k;
                piece.family = naves_core::catalog::Family::Rail;
                piece.model = "dz\\structures\\rail\\tracks\\rail_path.p3d".to_owned();
                piece.width = naves_core::rail::RAIL_BED_SINGLE_M;
                piece.start = pose(start.0, start.1, heading);
                piece.end = pose(end.0, end.1, heading);
                piece.origin = pose(
                    f64::midpoint(start.0, end.0),
                    f64::midpoint(start.1, end.1),
                    heading,
                );
                piece
            })
            .collect()
    }

    /// A ground rising to the north with a road and a track that cross, both drawn as OpenStreetMap draws them (plan
    /// Task 16, review N1): the bridge is a way of its own between two ways that carry on, and a side arm meets it at its
    /// far end node.
    ///
    /// `road_bridge` puts the deck on the road (the road chained `0:1-2`, `1:2-3` over the track at (100, 160) and
    /// `2:3-4`, with the side arm `3:3-5`), with the track one straight stretch; `false` puts it on the track (the track
    /// chained `100:1-2`, `101:2-3` over the road at (100, 145) and `102:3-4`, with the side arm `103:3-15`), with the
    /// road one straight stretch.
    fn chain_fixture(
        road_bridge: bool,
    ) -> (
        RoadGraph,
        naves_core::roadnet::Rails,
        PieceCatalog,
        Heightmap,
        Vec<Vec<naves_core::roadplace::PlacedRoad>>,
    ) {
        let road_chain = |bridge: bool| {
            let stretch =
                |id: &str, nodes: [i64; 2], from: (f64, f64), to: (f64, f64), over: bool| {
                    naves_core::roadnet::Stretch {
                        family: naves_core::catalog::Family::Asf3,
                        bridge: over,
                        layer: i8::from(over),
                        start: nodes[0],
                        end: nodes[1],
                        points: vec![from, to],
                        ..plain_stretch(id, true)
                    }
                };
            let mut stretches = vec![
                stretch("0:1-2", [1, 2], (0.0, 200.0), (60.0, 176.0), false),
                stretch("1:2-3", [2, 3], (60.0, 176.0), (140.0, 144.0), bridge),
                stretch("2:3-4", [3, 4], (140.0, 144.0), (200.0, 120.0), false),
                // the side arm at the bridge's far end node: it turns away and is no continuation
                stretch("3:3-5", [3, 5], (140.0, 144.0), (200.0, 168.0), false),
            ];
            if !bridge {
                stretches = vec![stretch(
                    "0:1-2",
                    [1, 2],
                    (0.0, 145.0),
                    (200.0, 145.0),
                    false,
                )];
            }
            stretches
        };
        let track_chain = |bridge: bool| {
            let stretch =
                |id: &str, nodes: [i64; 2], from: (f64, f64), to: (f64, f64), over: bool| {
                    naves_core::roadnet::Stretch {
                        family: naves_core::catalog::Family::Rail,
                        bridge: over,
                        layer: i8::from(over),
                        start: nodes[0],
                        end: nodes[1],
                        points: vec![from, to],
                        ..plain_stretch(id, true)
                    }
                };
            if bridge {
                vec![
                    stretch("100:1-2", [11, 12], (0.0, 160.0), (60.0, 158.0), false),
                    stretch("101:2-3", [12, 13], (60.0, 158.0), (140.0, 130.0), true),
                    stretch("102:3-4", [13, 14], (140.0, 130.0), (200.0, 120.0), false),
                    // the side arm at the bridge's far end node
                    stretch("103:3-15", [13, 15], (140.0, 130.0), (140.0, 60.0), false),
                ]
            } else {
                vec![stretch(
                    "100:1-2",
                    [11, 12],
                    (0.0, 160.0),
                    (200.0, 160.0),
                    false,
                )]
            }
        };
        let graph = RoadGraph {
            stretches: road_chain(road_bridge),
            crossings: Vec::new(),
        };
        let rails = naves_core::roadnet::Rails {
            stretches: track_chain(!road_bridge),
            ..naves_core::roadnet::Rails::default()
        };
        let chains: Vec<Vec<naves_core::roadplace::PlacedRoad>> = if road_bridge {
            vec![rail_pieces("100:1-2", (0.0, 160.0), (200.0, 160.0))]
        } else {
            vec![
                rail_pieces("100:1-2", (0.0, 160.0), (60.0, 158.0)),
                rail_pieces("101:2-3", (60.0, 158.0), (140.0, 130.0)),
                rail_pieces("102:3-4", (140.0, 130.0), (200.0, 120.0)),
                rail_pieces("103:3-15", (140.0, 130.0), (140.0, 60.0)),
            ]
        };
        // the ground rises to the north, so that a tie between the track and the road beside it has something to hold
        let mut base = flat_ground(100.0);
        let size = base.size;
        let cell = f64::from(base.cell_m);
        let width = usize::try_from(size).unwrap_or(0);
        for row in 0..width {
            let y = f64::from(u32::try_from(row).unwrap_or(0)) * cell;
            for col in 0..width {
                let at = row * width + col;
                if let Some(h) = base.h.get_mut(at) {
                    *h = narrow(100.0 + 0.3 * (y - 160.0));
                }
            }
        }
        (
            graph,
            rails,
            naves_core::catalog::testing::synthetic_catalog(),
            base,
            chains,
        )
    }

    /// The rail strips of the chained fixture solved with `banks` and the rail pieces the fixture has.
    fn chained_solve(
        fixture: &(
            RoadGraph,
            naves_core::roadnet::Rails,
            PieceCatalog,
            Heightmap,
            Vec<Vec<naves_core::roadplace::PlacedRoad>>,
        ),
        banks: &[naves_core::corridor::BankTie],
    ) -> (Placed, Vec<RoadStrip>) {
        let (graph, rails, catalog, base, chains) = fixture;
        place_once_rails_shared(
            graph,
            catalog,
            base,
            &[],
            &[],
            &[],
            &[],
            Some(RailInput {
                rails,
                chains,
                max_grade: 0.05,
                branch_ties: &[],
                nodes: &[],
                uncut: None,
            }),
            banks,
            None,
            &BTreeSet::new(),
            None,
        )
        .unwrap()
    }

    #[test]
    fn a_chained_road_bridge_over_a_track_reaches_its_clearance() {
        // the topology of the T1 sites (plan Task 16, fix round 2, review N1): approach, bridge, approach — and a side arm
        // at the bridge's far end node. Without the rule nothing falls, the tie pulls the deck to the track's height and the
        // clearance is not reached; with it the deck stands where its crossing asks
        let fixture = chain_fixture(true);
        let (graph, rails, catalog, _, _) = &fixture;
        let tracks = |_: &naves_core::roadnet::Stretch| 1_u8;
        let with = banks_of(graph, rails, &[], catalog, &tracks);
        let without = naves_core::corridor::bank_ties(&crate::corridor_stage::members(
            graph,
            rails,
            &[],
            catalog,
            &tracks,
            false,
        ));
        assert!(with.len() < without.len(), "the bridge took no tie away");
        // the ties of each road stretch to the track: those in the 25 m that lead up to the bridge fall, because the
        // bridge `1:2-3` is the pair's grade separation and the arms `0:1-2` and `2:3-4` carry it on; those further along
        // the approaches stay, and so does every tie of the side arm at the bridge's far end node
        let hold_m = naves_core::reroute::PLAN_BRIDGE_HOLD_M;
        for (approach, node) in [("0:1-2", (60.0, 176.0)), ("2:3-4", (140.0, 144.0))] {
            assert!(
                ties_near(&without, approach, node, hold_m) > 0,
                "the last {hold_m} m of {approach} run beside the track: {without:?}"
            );
            assert_eq!(
                ties_near(&with, approach, node, hold_m),
                0,
                "a tie of the bridge's approach {approach} inside its hold stayed: {with:?}"
            );
        }
        // the side arm at the bridge's far end node is no continuation and keeps every tie it has
        assert_eq!(
            ties_of(&with, "3:3-5"),
            ties_of(&without, "3:3-5"),
            "the side arm lost a tie: {with:?} and {without:?}"
        );
        let (kept, rail_kept) = chained_solve(&fixture, &with);
        let (_, rail_loose) = chained_solve(&fixture, &without);
        let crossing = (100.0, 160.0);
        let deck = height_at(&kept.profiles.strips, crossing, true);
        let under = height_at(&rail_kept, crossing, false);
        assert!(
            deck - under >= naves_core::profile::BRIDGE_CLEARANCE_M,
            "the deck is {:.2} m above the track, less than the {:.1} m a bridge over it keeps",
            deck - under,
            naves_core::profile::BRIDGE_CLEARANCE_M
        );
        same_rail_heights(&rail_kept, &rail_loose);
    }

    #[test]
    fn a_chained_rail_bridge_over_a_road_reaches_its_clearance() {
        // the mirror case: the track is the chained one and crosses the road on the middle stretch, so the ties fall on the
        // arms that carry the bridge on and the road below it keeps its own profile
        let fixture = chain_fixture(false);
        let (graph, rails, catalog, _, _) = &fixture;
        let tracks = |_: &naves_core::roadnet::Stretch| 1_u8;
        let with = banks_of(graph, rails, &[], catalog, &tracks);
        let without = naves_core::corridor::bank_ties(&crate::corridor_stage::members(
            graph,
            rails,
            &[],
            catalog,
            &tracks,
            false,
        ));
        assert!(with.len() < without.len(), "the bridge took no tie away");
        // the mirror: the ties of the track's approach in the 25 m that lead up to its bridge fall, and the road under
        // the bridge keeps its own profile; the side arm at the bridge's far end node keeps its ties
        let hold_m = naves_core::reroute::PLAN_BRIDGE_HOLD_M;
        assert!(
            ties_near(&without, "100:1-2", (60.0, 158.0), hold_m) > 0,
            "the track's approach runs beside the road: {without:?}"
        );
        assert_eq!(
            ties_near(&with, "100:1-2", (60.0, 158.0), hold_m),
            0,
            "a tie of the track's approach inside its hold stayed: {with:?}"
        );
        assert_eq!(
            ties_of(&with, "103:3-15"),
            ties_of(&without, "103:3-15"),
            "the side arm lost a tie: {with:?} and {without:?}"
        );
        let (kept, rail_kept) = chained_solve(&fixture, &with);
        let (_, rail_loose) = chained_solve(&fixture, &without);
        let crossing = (100.0, 145.0);
        let over = height_at(&rail_kept, crossing, false);
        let road = height_at(&kept.profiles.strips, crossing, true);
        let needed =
            naves_core::rail::RAIL_CLEARANCE_M - naves_core::rail::RAIL_HEAD_ABOVE_PROFILE_M;
        assert!(
            over - road >= needed - naves_core::profile::CLEARANCE_TOLERANCE_M,
            "the track's profile is {:.2} m above the road, less than the {needed:.2} m it keeps there",
            over - road
        );
        same_rail_heights(&rail_kept, &rail_loose);
    }

    /// How many of `ties` hold the member `id`: its id is the tie's `a` where it is the rail of the pair, its `b` else.
    fn ties_of(ties: &[naves_core::corridor::BankTie], id: &str) -> usize {
        ties.iter()
            .filter(|tie| {
                tie.a == id || matches!(&tie.b, naves_core::corridor::TieEnd::Member(b) if b == id)
            })
            .count()
    }

    /// How many of `ties` hold the member `id` at an end within `reach` metres of `at`: the ties of the part of a line
    /// that leads up to a bridge, which is the part a bridge's approach holds.
    fn ties_near(
        ties: &[naves_core::corridor::BankTie],
        id: &str,
        at: (f64, f64),
        reach: f64,
    ) -> usize {
        ties.iter()
            .filter_map(|tie| {
                if tie.a == id {
                    Some(tie.at_a)
                } else if matches!(&tie.b, naves_core::corridor::TieEnd::Member(b) if b == id) {
                    Some(tie.at_b)
                } else {
                    None
                }
            })
            .filter(|end| (end.0 - at.0).hypot(end.1 - at.1) < reach)
            .count()
    }

    /// Every joint of every rail strip of `kept` has the same height as the one of `loose`, to a micrometre.
    fn same_rail_heights(kept: &[RoadStrip], loose: &[RoadStrip]) {
        assert_eq!(kept.len(), loose.len(), "the same track pieces");
        for (a, b) in kept.iter().zip(loose) {
            assert_eq!(a.joints.len(), b.joints.len());
            for (left, right) in a.joints.iter().zip(&b.joints) {
                assert!(
                    (left.2 - right.2).abs() < 1e-6,
                    "the track's height at ({:.1}, {:.1}) is {:.6} m with the exclusion and {:.6} m without it",
                    left.0,
                    left.1,
                    left.2,
                    right.2
                );
            }
        }
    }

    #[test]
    fn a_road_bridge_over_a_track_reaches_its_clearance_without_a_bank_tie() {
        // a road bridge over a track (plan Task 16, ruling of fix round 1): no bank tie of the crossing, so the deck keeps
        // the clearance the crossing asks for instead of being pulled down to the track's height, and the track's own
        // heights are the ones the solve gives it with the exclusion on or off — a tie is road-sided
        let (graph, rails, catalog, base, chains) = crossing_fixture(true, false);
        let tracks = |_: &naves_core::roadnet::Stretch| 1_u8;
        let with = banks_of(&graph, &rails, &[], &catalog, &tracks);
        let without = naves_core::corridor::bank_ties(&crate::corridor_stage::members(
            &graph,
            &rails,
            &[],
            &catalog,
            &tracks,
            false,
        ));
        assert!(
            !without.is_empty(),
            "the road and the track run beside each other without the exclusion"
        );
        // every tie the exclusion takes away is one at the crossing
        for tie in &without {
            let near = (tie.at_a.0 - 100.0).hypot(tie.at_a.1 - 160.0) < 30.0
                || (tie.at_b.0 - 100.0).hypot(tie.at_b.1 - 160.0) < 30.0;
            if near {
                assert!(
                    !with.contains(tie),
                    "a bank tie at the crossing of a road bridge: {tie:?}"
                );
            }
        }
        assert!(with.len() < without.len(), "{with:?} and {without:?}");
        let solve = |banks: &[naves_core::corridor::BankTie]| {
            place_once_rails_shared(
                &graph,
                &catalog,
                &base,
                &[],
                &[],
                &[],
                &[],
                Some(RailInput {
                    rails: &rails,
                    chains: &chains,
                    max_grade: 0.05,
                    branch_ties: &[],
                    nodes: &[],
                    uncut: None,
                }),
                banks,
                None,
                &BTreeSet::new(),
                None,
            )
            .unwrap()
        };
        let (kept, rail_kept) = solve(&with);
        let (_, rail_loose) = solve(&without);
        let crossing = (100.0, 160.0);
        let deck = height_at(&kept.profiles.strips, crossing, true);
        let under = height_at(&rail_kept, crossing, false);
        assert!(
            deck - under >= naves_core::profile::BRIDGE_CLEARANCE_M,
            "the deck is {:.2} m above the track, less than the {:.1} m a bridge over it keeps",
            deck - under,
            naves_core::profile::BRIDGE_CLEARANCE_M
        );
        // the track's heights are the same with the exclusion and without it
        assert_eq!(rail_kept.len(), rail_loose.len(), "the same track pieces");
        for (a, b) in rail_kept.iter().zip(&rail_loose) {
            assert_eq!(a.joints.len(), b.joints.len());
            for (left, right) in a.joints.iter().zip(&b.joints) {
                assert!(
                    (left.2 - right.2).abs() < 1e-6,
                    "the track's height at ({:.1}, {:.1}) is {:.6} m with the exclusion and {:.6} m without it",
                    left.0,
                    left.1,
                    left.2,
                    right.2
                );
            }
        }
    }

    #[test]
    fn a_road_under_a_rail_bridge_reaches_its_clearance_without_a_bank_tie() {
        // the other way round: the track on a bridge over the road. The track is held and keeps its clearance over the road
        // it crosses, and the road's own profile keeps what the solve gives it below — no tie pulls either to the other
        let (graph, rails, catalog, base, chains) = crossing_fixture(false, true);
        let tracks = |_: &naves_core::roadnet::Stretch| 1_u8;
        let with = banks_of(&graph, &rails, &[], &catalog, &tracks);
        let without = naves_core::corridor::bank_ties(&crate::corridor_stage::members(
            &graph,
            &rails,
            &[],
            &catalog,
            &tracks,
            false,
        ));
        assert!(!without.is_empty(), "the two run beside each other");
        assert!(with.len() < without.len(), "{with:?} and {without:?}");
        let solve = |banks: &[naves_core::corridor::BankTie]| {
            place_once_rails_shared(
                &graph,
                &catalog,
                &base,
                &[],
                &[],
                &[],
                &[],
                Some(RailInput {
                    rails: &rails,
                    chains: &chains,
                    max_grade: 0.05,
                    branch_ties: &[],
                    nodes: &[],
                    uncut: None,
                }),
                banks,
                None,
                &BTreeSet::new(),
                None,
            )
            .unwrap()
        };
        let (kept, rail_kept) = solve(&with);
        let (_, rail_loose) = solve(&without);
        let crossing = (100.0, 160.0);
        let over = height_at(&rail_kept, crossing, false);
        let road = height_at(&kept.profiles.strips, crossing, true);
        // the clearance is kept from the rail heads, and the solved profile lies the height of the heads below them
        let needed =
            naves_core::rail::RAIL_CLEARANCE_M - naves_core::rail::RAIL_HEAD_ABOVE_PROFILE_M;
        assert!(
            over - road >= needed - naves_core::profile::CLEARANCE_TOLERANCE_M,
            "the track's profile is {:.2} m above the road, less than the {needed:.2} m it keeps there",
            over - road
        );
        for (a, b) in rail_kept.iter().zip(&rail_loose) {
            assert_eq!(a.joints.len(), b.joints.len());
            for (left, right) in a.joints.iter().zip(&b.joints) {
                assert!(
                    (left.2 - right.2).abs() < 1e-6,
                    "the track's height at ({:.1}, {:.1}) is {:.6} m with the exclusion and {:.6} m without it",
                    left.0,
                    left.1,
                    left.2,
                    right.2
                );
            }
        }
    }

    /// The rails of a build with one railway stretch of 200 m along the x axis, id `100:1-2`, and a report in which one
    /// exception of that stretch and the road `101:3-4` covers `part_from` to `part_to` metres of it.
    fn cut_fixture(
        part_from: f64,
        part_to: f64,
    ) -> (
        naves_core::roadnet::Rails,
        crate::corridor_stage::CorridorReport,
    ) {
        let run = |from_m: f64, to_m: f64| naves_core::corridor::Run {
            a: 0,
            b: 1,
            at: (f64::midpoint(from_m, to_m), 0.0),
            length_m: to_m - from_m,
            from_m,
            to_m,
            gap_m: -1.0,
            short_m: 3.0,
            summed_m2: 3.0 * (to_m - from_m),
        };
        let rails = naves_core::roadnet::Rails {
            stretches: vec![naves_core::roadnet::Stretch {
                points: vec![(0.0, 0.0), (200.0, 0.0)],
                ..plain_stretch("100:1-2", true)
            }],
            ..naves_core::roadnet::Rails::default()
        };
        let report = crate::corridor_stage::CorridorReport {
            ids: vec![
                (naves_core::corridor::Kind::Rail, "100:1-2".to_owned()),
                (naves_core::corridor::Kind::Road, "101:3-4".to_owned()),
            ],
            exceptions: vec![naves_core::corridor::Exception {
                run: run(part_from, part_to),
                cause: naves_core::corridor::Cause::Crossing,
                held_by: "100:9-10".to_owned(),
                from_at: (part_from, 0.0),
                to_at: (part_to, 0.0),
            }],
            ..crate::corridor_stage::CorridorReport::default()
        };
        (rails, report)
    }

    /// A clearance run of the stretch `100:1-2` beside the road `101:3-4`, from `from_m` to `to_m` of its line, worst at
    /// `at`.
    fn cut_run(from_m: f64, at: (f64, f64), to_m: f64) -> ClearanceRun {
        ClearanceRun {
            stretch: "100:1-2".to_owned(),
            road: "101:3-4".to_owned(),
            at,
            distance_m: 3.4,
            shortfall_m: 3.4,
            length_m: to_m - from_m,
            summed_m2: 3.4 * (to_m - from_m),
            from_m,
            to_m,
        }
    }

    #[test]
    fn a_clearance_run_is_cut_into_the_part_its_cause_holds_and_the_rest() {
        // one 146 m clearance run and a 20 m crossing hold inside it (plan Task 16, fix round 1, C1): a 20 m
        // `corridor_exception` and a `road_rail_conflict` of the 126 m no cause holds, each with its own length and place
        let (rails, report) = cut_fixture(60.0, 80.0);
        let run = cut_run(0.0, (73.0, 0.0), 146.0);
        let found = clearance_findings(std::slice::from_ref(&run), Some(&report), &[], &rails);
        assert_eq!(found.len(), 3, "{found:?}");
        assert_eq!(found[0].rule, Rule::RoadRailConflict, "{:?}", found[0]);
        assert!(
            found[0].message.contains("over 60 m"),
            "{}",
            found[0].message
        );
        assert!(
            (found[0].at.0 - 30.0).abs() < 1e-6,
            "the first conflict lies at the middle of its own 60 m: {:?}",
            found[0].at
        );
        assert_eq!(found[1].rule, Rule::CorridorException, "{:?}", found[1]);
        assert!(
            found[1].message.contains("over 20 m"),
            "{}",
            found[1].message
        );
        assert!(
            found[1].message.contains("100:9-10"),
            "{}",
            found[1].message
        );
        assert!((found[1].at.0 - 70.0).abs() < 1e-6, "{:?}", found[1].at);
        assert_eq!(found[2].rule, Rule::RoadRailConflict, "{:?}", found[2]);
        assert!(
            found[2].message.contains("over 66 m"),
            "{}",
            found[2].message
        );
        // the pieces are the run's own metres and no more: 60 + 20 + 66 m
        let covered: f64 = cut_clearance_run(&run, &report, &rails)
            .iter()
            .map(|piece| piece.length_m)
            .sum();
        assert!((covered - 146.0).abs() < 1e-6, "{covered} m of pieces");
        // and a run the step has no part for is one conflict of its whole length
        let (rails, report) = cut_fixture(160.0, 180.0);
        let found = clearance_findings(std::slice::from_ref(&run), Some(&report), &[], &rails);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].rule, Rule::RoadRailConflict, "{:?}", found[0]);
        assert!(
            found[0].message.contains("over 146 m"),
            "{}",
            found[0].message
        );
    }

    #[test]
    fn a_clearance_run_is_not_explained_by_a_part_that_lies_beyond_it() {
        // the case of the map at (5981, 6977) in fix round 0: the 66 m run's worst place is 40 m from the 24 m part of its
        // pair, inside the reach the whole-run match had, and its own extent ends 4 m before the part begins. The part
        // explains the run that lies on it and no other, so its message is told once (plan Task 16, fix round 1, C1)
        let (rails, report) = cut_fixture(100.0, 124.0);
        let beyond = cut_run(30.0, (66.0, 0.0), 96.0);
        let on_it = cut_run(100.0, (112.0, 0.0), 124.0);
        let found = clearance_findings(&[beyond, on_it], Some(&report), &[], &rails);
        assert_eq!(found.len(), 2, "{found:?}");
        assert_eq!(found[0].rule, Rule::RoadRailConflict, "{:?}", found[0]);
        assert!(
            found[0].message.contains("over 66 m"),
            "{}",
            found[0].message
        );
        assert_eq!(found[1].rule, Rule::CorridorException, "{:?}", found[1]);
        assert!(
            found[1].message.contains("over 24 m"),
            "{}",
            found[1].message
        );
        assert_eq!(
            found
                .iter()
                .filter(|v| v.message.contains("100:9-10"))
                .count(),
            1,
            "the part is told once: {found:?}"
        );
    }

    #[test]
    fn a_run_of_a_pair_with_a_cause_is_an_exception_and_the_other_one_is_a_conflict() {
        // one pair, two runs (spec 5.5, plan Task 15): the run inside the bridge is a `corridor_exception`, the one 300 m
        // along has no cause and stays a `road_rail_conflict` — a defect is never hidden behind the exception of the other
        // run of its pair
        let exception = naves_core::corridor::Exception {
            run: naves_core::corridor::Run {
                a: 0,
                b: 1,
                at: (100.0, 0.0),
                length_m: 25.0,
                from_m: 75.0,
                to_m: 100.0,
                gap_m: -1.0,
                short_m: 3.0,
                summed_m2: 75.0,
            },
            cause: naves_core::corridor::Cause::Bridge,
            held_by: "bridge/1".to_owned(),
            from_at: (75.0, 0.0),
            to_at: (100.0, 0.0),
        };
        let report = crate::corridor_stage::CorridorReport {
            ids: vec![
                (naves_core::corridor::Kind::Rail, "100:1-2".to_owned()),
                (naves_core::corridor::Kind::Road, "101:3-4".to_owned()),
            ],
            exceptions: vec![exception],
            ..crate::corridor_stage::CorridorReport::default()
        };
        let runs = vec![
            clearance_of("100:1-2", "101:3-4", (102.0, 0.0), 25.0),
            clearance_of("100:1-2", "101:3-4", (400.0, 0.0), 60.0),
        ];
        let found = clearance_findings(
            &runs,
            Some(&report),
            &[],
            &naves_core::roadnet::Rails::default(),
        );
        assert_eq!(found.len(), 2, "{found:?}");
        assert_eq!(found[0].rule, Rule::CorridorException, "{:?}", found[0]);
        assert!(
            found[0].message.contains("bridge/1"),
            "{}",
            found[0].message
        );
        assert_eq!(found[1].rule, Rule::RoadRailConflict, "{:?}", found[1]);
        assert_eq!(found[1].at, (400.0, 0.0));
        // and without a report both are the defect they were before
        let none = clearance_findings(&runs, None, &[], &naves_core::roadnet::Rails::default());
        assert!(none.iter().all(|v| v.rule == Rule::RoadRailConflict));
    }

    /// A run of pieces of the stretch `100:1-2` on the road `101:3-4`: `metres` of pieces from `from_m` along the straight line
    /// of the stretch (see [`cut_fixture`]), `pieces` of them.
    fn pieces_from(from_m: f64, metres: f64, pieces: usize) -> OnRoadRun {
        OnRoadRun {
            stretch: "100:1-2".to_owned(),
            road: 1,
            road_name: "101:3-4".to_owned(),
            first: 0,
            last: pieces - 1,
            metres,
            at: (from_m, 0.0),
            left_out: false,
            kept: 0,
        }
    }

    #[test]
    fn a_run_of_pieces_inside_a_part_its_cause_holds_is_no_rail_piece_on_road() {
        // the exception part is 60 m to 80 m of the clearance run of 0 m to 146 m; the pieces lie on 62 m to 78 m: the finding
        // that is cut for the part tells them, and no `rail_piece_on_road` is made (spec 5.5, plan Task 15)
        let (rails, report) = cut_fixture(60.0, 80.0);
        let run = pieces_from(62.0, 16.0, 4);
        let clearance = [cut_run(0.0, (73.0, 0.0), 146.0)];
        assert_eq!(
            on_road_findings(
                std::slice::from_ref(&run),
                Some(&report),
                &clearance,
                &rails
            ),
            [] as [naves_core::validate::Violation; 0]
        );
        let found = clearance_findings(
            &clearance,
            Some(&report),
            std::slice::from_ref(&run),
            &rails,
        );
        let told: Vec<_> = found
            .iter()
            .filter(|v| v.rule == Rule::CorridorException)
            .collect();
        assert_eq!(told.len(), 1, "{found:?}");
        assert!(
            told[0].message.contains("4 piece(s) of track (16 m)")
                && told[0].message.contains("stand on road 101:3-4"),
            "{}",
            told[0].message
        );
        // the conflicts around the part say nothing of it
        assert!(
            found
                .iter()
                .filter(|v| v.rule == Rule::RoadRailConflict)
                .all(|v| !v.message.contains("stand on road")),
            "{found:?}"
        );
    }

    #[test]
    fn a_run_of_pieces_that_a_cause_holds_in_part_splits_into_a_carried_part_and_a_reported_one() {
        // 60 m of pieces from 50 m to 110 m, the cause holds 60 m to 80 m: 20 m are the exception's (its note says so) and the
        // other 40 m are a `rail_piece_on_road` of their own (review I2 of B3b)
        let (rails, report) = cut_fixture(60.0, 80.0);
        let run = pieces_from(50.0, 60.0, 6);
        let clearance = [cut_run(0.0, (73.0, 0.0), 146.0)];
        let open = on_road_findings(
            std::slice::from_ref(&run),
            Some(&report),
            &clearance,
            &rails,
        );
        assert_eq!(open.len(), 1, "{open:?}");
        assert_eq!(open[0].rule, Rule::RailPieceOnRoad);
        assert!(
            open[0]
                .message
                .contains("40 m of the run are held by no corridor_exception (20 m are)"),
            "{}",
            open[0].message
        );
        let found = clearance_findings(
            &clearance,
            Some(&report),
            std::slice::from_ref(&run),
            &rails,
        );
        let told: Vec<_> = found
            .iter()
            .filter(|v| v.rule == Rule::CorridorException)
            .collect();
        assert_eq!(told.len(), 1, "{found:?}");
        assert!(
            told[0]
                .message
                .contains("20 m of the 6 piece(s) of track (60 m)"),
            "{}",
            told[0].message
        );
        let sites = on_road_sites(
            std::slice::from_ref(&run),
            Some(&report),
            &clearance,
            &rails,
        );
        assert!(!sites[0].carried);
        assert!((sites[0].open_m - 40.0).abs() < 1e-6, "{}", sites[0].open_m);
    }

    #[test]
    fn a_rest_of_a_run_beyond_the_part_is_reported_whatever_its_length() {
        // 15 m of pieces from 75 m, the cause holds 60 m to 80 m: 5 m are the exception's and the 10 m after the part are in
        // no finding unless they are reported (review M1 of B3b: a rest of at most 10 m was taken for the part's although it
        // lay beyond it, and 5 m of a 15 m run appeared nowhere)
        let (rails, report) = cut_fixture(60.0, 80.0);
        let run = pieces_from(75.0, 15.0, 3);
        let clearance = [cut_run(0.0, (73.0, 0.0), 146.0)];
        let open = on_road_findings(
            std::slice::from_ref(&run),
            Some(&report),
            &clearance,
            &rails,
        );
        assert_eq!(open.len(), 1, "{open:?}");
        assert!(
            open[0]
                .message
                .contains("10 m of the run are held by no corridor_exception (5 m are)"),
            "{}",
            open[0].message
        );
        let sites = on_road_sites(
            std::slice::from_ref(&run),
            Some(&report),
            &clearance,
            &rails,
        );
        assert!((sites[0].open_m - 10.0).abs() < 1e-6, "{}", sites[0].open_m);
    }

    #[test]
    fn a_partly_carried_finding_stands_in_the_open_part_of_the_run() {
        // 60 m of pieces from 40 m to 100 m, the cause holds 60 m to 70 m: the open parts are 40 m to 60 m and 70 m to 100 m,
        // and the finding stands in the larger, at its middle (85 m), not at the first piece (review M2 of B3b)
        let (rails, report) = cut_fixture(60.0, 70.0);
        let run = pieces_from(40.0, 60.0, 6);
        let clearance = [cut_run(0.0, (73.0, 0.0), 146.0)];
        let open = on_road_findings(
            std::slice::from_ref(&run),
            Some(&report),
            &clearance,
            &rails,
        );
        assert_eq!(open.len(), 1, "{open:?}");
        assert!(
            (open[0].at.0 - 85.0).abs() < 1.0 && open[0].at.1.abs() < 1.0,
            "{:?}",
            open[0].at
        );
    }

    #[test]
    fn track_that_no_exception_finding_carries_stays_a_rail_piece_on_road() {
        // the exception part at 60 m to 80 m is a finding only of a clearance run that overlaps it: the clearance run of 100 m
        // to 200 m does not, so the pieces on the part have no finding and no note, and stay reported whole; the same for pieces
        // away from every part, and for a platform's run
        let (rails, report) = cut_fixture(60.0, 80.0);
        let run = pieces_from(62.0, 16.0, 4);
        let apart = [cut_run(100.0, (150.0, 0.0), 200.0)];
        let found = on_road_findings(std::slice::from_ref(&run), Some(&report), &apart, &rails);
        assert_eq!(found.len(), 1, "track on a road vanished");
        assert!(!found[0].message.contains("held by no corridor_exception"));
        assert_eq!(
            on_road_findings(std::slice::from_ref(&run), Some(&report), &[], &rails).len(),
            1
        );
        let away = pieces_from(120.0, 16.0, 4);
        let clearance = [cut_run(0.0, (73.0, 0.0), 146.0)];
        assert_eq!(
            on_road_findings(
                std::slice::from_ref(&away),
                Some(&report),
                &clearance,
                &rails
            )
            .len(),
            1
        );
        let platform = [ClearanceRun {
            road: "platform of 5:1-2".to_owned(),
            ..cut_run(0.0, (73.0, 0.0), 146.0)
        }];
        assert_eq!(
            on_road_findings(std::slice::from_ref(&run), Some(&report), &platform, &rails).len(),
            1
        );
        // without the report, or with a stretch the rails do not have, nothing is carried
        assert_eq!(
            on_road_findings(std::slice::from_ref(&run), None, &clearance, &rails).len(),
            1
        );
        assert_eq!(
            on_road_findings(
                std::slice::from_ref(&run),
                Some(&report),
                &clearance,
                &naves_core::roadnet::Rails::default()
            )
            .len(),
            1
        );
    }

    #[test]
    fn the_sites_of_track_on_a_road_keep_their_cause() {
        let (rails, report) = cut_fixture(60.0, 80.0);
        let run = pieces_from(62.0, 16.0, 4);
        let clearance = [cut_run(0.0, (73.0, 0.0), 146.0)];
        let sites = on_road_sites(
            std::slice::from_ref(&run),
            Some(&report),
            &clearance,
            &rails,
        );
        assert_eq!(sites.len(), 1);
        assert!(sites[0].carried);
        assert!(!on_road_sites(std::slice::from_ref(&run), Some(&report), &[], &rails)[0].carried);
        assert_eq!((sites[0].pieces, sites[0].metres), (4, 16.0));
        // the run is too long to be left out: its pieces are kept (and told)
        assert_eq!(sites[0].left_out, 0);
        let mut short = run.clone();
        short.left_out = true;
        short.kept = 1;
        assert_eq!(on_road_sites(&[short], None, &[], &rails)[0].left_out, 3);
        assert_eq!(
            sites[0].cause,
            Some((naves_core::corridor::Cause::Crossing, "100:9-10".to_owned()))
        );
        // with no report the same run has no cause
        let bare = on_road_sites(std::slice::from_ref(&run), None, &[], &rails);
        assert_eq!(bare[0].cause, None);
    }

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
                service: false,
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
                unclassified: false,
                small_street: false,
                look: naves_core::catalog::RoadLook::Own,
            },
            points: vec![(0.0, 0.0), (50.0, 0.0)],
            nodes: vec![id * 10, id * 10 + 1],
        }
    }

    #[test]
    fn a_bank_tie_the_height_solve_gave_up_is_a_road_rail_conflict() {
        use naves_core::corridor::BankExcess;
        let excesses = [BankExcess {
            at: (120.0, 15.0),
            a: "road/1".to_owned(),
            b: String::new(),
            at_b: (120.0, 0.0),
            over_m: 2.5,
            water: false,
            soft: false,
        }];
        let found = bank_tie_findings(&excesses);
        assert_eq!(found.len(), 1, "one tie, one finding: {found:?}");
        let finding = found.first().unwrap();
        assert_eq!(finding.rule, Rule::RoadRailConflict);
        assert_eq!(finding.at, (120.0, 15.0));
        assert!(
            finding
                .message
                .contains("the road cannot come to the track's height"),
            "{}",
            finding.message
        );
        assert!(
            finding.message.contains("the track at (120, 0)"),
            "{}",
            finding.message
        );
    }

    #[test]
    fn a_tie_to_water_the_road_cannot_keep_is_no_finding_by_itself() {
        // whether the road stands in water is measured on the water that is laid
        use naves_core::corridor::BankExcess;
        let excesses = [BankExcess {
            at: (60.0, 40.0),
            a: "road/7".to_owned(),
            b: String::new(),
            at_b: (60.0, 40.0),
            over_m: -1.25,
            water: true,
            soft: false,
        }];
        let found = bank_tie_findings(&excesses);
        assert!(found.is_empty(), "{found:?}");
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
    fn a_turned_model_leans_the_other_way_on_the_same_grade() {
        for grade in [0.04, 0.01, -0.03] {
            let forward = deck_pitch(grade, false);
            assert!(
                forward != 0.0 && forward.signum() == grade.signum(),
                "{grade}: {forward}"
            );
            assert!((deck_pitch(grade, true) + forward).abs() < 1e-12, "{grade}");
        }
        assert!(deck_pitch(0.0, true).abs() < 1e-12);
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

    #[test]
    fn a_line_moved_across_a_road_is_still_short_along_it_in_the_table_after() {
        // the line as OpenStreetMap has it runs 10 m beside a road and never crosses it; the line as placed cuts the road at a
        // shallow angle: the crossing of the placed line is no zone, the road is short along it (R61)
        let road = naves_core::railclear::Neighbour {
            line: vec![(0.0, -100.0), (0.0, 500.0)],
            half_width: 3.0,
            ends: [true, true],
        };
        let osm = vec![(10.0, 0.0), (10.0, 400.0)];
        let moved = vec![(10.0, 0.0), (10.0, 100.0), (-4.0, 300.0), (-4.0, 400.0)];
        let around = naves_core::railclear::Surroundings::new(
            vec![road],
            std::slice::from_ref(&osm),
            naves_core::railclear::RAIL_ROAD_CLEARANCE_M,
        );
        let mut targets = BTreeMap::new();
        targets.insert(
            "rail".to_string(),
            around.targets(&osm, 2.0, naves_core::railclear::RAIL_ROAD_CLEARANCE_M),
        );
        let roads = RailRoads {
            road_count: 1,
            platforms: Vec::new(),
            ids: vec!["road".to_string()],
            around,
        };
        let rails = naves_core::roadnet::Rails {
            stretches: vec![naves_core::roadnet::Stretch {
                points: moved,
                ..plain_stretch("rail", true)
            }],
            ..naves_core::roadnet::Rails::default()
        };
        let table = clearance_after(&rails, &roads, &targets);
        let along: f64 = table.iter().map(|r| r.length_m).sum();
        // from where the line comes within 9 m of the centre (y about 130) to its end
        assert!(along > 250.0, "{table:?}");
    }

    #[test]
    fn a_road_stretch_ends_only_where_no_other_vehicle_road_meets_it() {
        // a dead end (node 3) and a junction with a bridge (node 2): only the dead end is a road's end
        let road = |id: &str, start: i64, end: i64| naves_core::roadnet::Stretch {
            points: vec![(0.0, 0.0), (10.0, 0.0)],
            start,
            end,
            ..plain_stretch(id, true)
        };
        let graph = RoadGraph {
            stretches: vec![
                road("a", 2, 3),
                naves_core::roadnet::Stretch {
                    bridge: true,
                    ..road("b", 1, 2)
                },
            ],
            crossings: Vec::new(),
        };
        let roads = RailRoads::from_graph(
            &graph,
            &naves_core::roadnet::Rails::default(),
            &flat_ground(0.0),
        );
        assert_eq!(roads.around.roads().len(), 1);
        assert_eq!(roads.around.roads()[0].ends, [false, true]);
    }

    fn plain_stretch(id: &str, earthwork: bool) -> naves_core::roadnet::Stretch {
        naves_core::roadnet::Stretch {
            service: false,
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
            unclassified: false,
            small_street: false,
            look: naves_core::catalog::RoadLook::Own,
            path: false,
            ways: Vec::new(),
        }
    }

    #[test]
    fn decks_and_tunnels_are_not_tied_to_water_and_their_approaches_are_held() {
        let stretch = |id: &str, bridge: bool, tunnel: bool, x: f64, nodes: [i64; 2]| {
            naves_core::roadnet::Stretch {
                bridge,
                tunnel,
                points: vec![(x, 0.0), (x + 100.0, 0.0)],
                start: nodes[0],
                end: nodes[1],
                ..plain_stretch(id, true)
            }
        };
        let graph = RoadGraph {
            stretches: vec![
                stretch("approach", false, false, 0.0, [1, 2]),
                stretch("deck", true, false, 100.0, [2, 3]),
                stretch("tunnel", false, true, 300.0, [4, 5]),
            ],
            ..RoadGraph::default()
        };
        let catalog = naves_core::catalog::testing::synthetic_catalog();
        let lines = roads_beside_water(
            &graph,
            &naves_core::roadnet::Rails::default(),
            &catalog,
            &|_| 1,
        );
        let ids: Vec<&str> = lines.iter().map(|member| member.id.as_str()).collect();
        assert_eq!(ids, ["approach"]);
        assert!(
            lines.iter().all(|member| member
                .holds
                .iter()
                .any(|hold| hold.cause == naves_core::corridor::Cause::Bridge)),
            "{lines:?}"
        );
    }

    /// A road of 100 m at y = 0 from x = 100 to x = 200, built as a fill over a pipe at (150, 0).
    fn culvert_fill() -> naves_core::roadnet::Stretch {
        naves_core::roadnet::Stretch {
            points: vec![(100.0, 0.0), (200.0, 0.0)],
            start: 2,
            end: 3,
            bridge_kind: Some(naves_core::bridgekind::BridgeKind::Culvert {
                crossings: vec![naves_core::bridgekind::CulvertCrossing {
                    kind: naves_core::features::WaterKind::Stream,
                    at: (150.0, 0.0),
                    heading: (0.0, 1.0),
                    ground: 100.0,
                    height: 1.0,
                    scale: 0.8,
                    bottom: 98.5,
                    count: 1,
                }],
                pipe: naves_core::catalog::testing::synthetic_catalog()
                    .pipe()
                    .unwrap()
                    .clone(),
            }),
            ..plain_stretch("fill", true)
        }
    }

    #[test]
    fn a_bridge_built_as_a_culvert_fill_keeps_its_approaches_clear_of_the_water() {
        // the fill stands over its pipes, above the water: the road leading up to it must not be held down to the bank top
        let approach = naves_core::roadnet::Stretch {
            points: vec![(0.0, 0.0), (100.0, 0.0)],
            start: 1,
            end: 2,
            ..plain_stretch("approach", true)
        };
        let graph = RoadGraph {
            stretches: vec![approach, culvert_fill()],
            ..RoadGraph::default()
        };
        let lines = roads_beside_water(
            &graph,
            &naves_core::roadnet::Rails::default(),
            &naves_core::catalog::testing::synthetic_catalog(),
            &|_| 1,
        );
        let ids: Vec<&str> = lines.iter().map(|member| member.id.as_str()).collect();
        assert_eq!(ids, ["approach"]);
        assert!(
            lines.iter().all(|member| member
                .holds
                .iter()
                .any(|hold| hold.cause == naves_core::corridor::Cause::Bridge)),
            "{lines:?}"
        );
    }

    #[test]
    fn the_ground_under_the_water_is_stony_and_the_bank_stays() {
        let ground = Heightmap {
            size: 26,
            cell_m: 4.0,
            h: (0..26 * 26)
                .map(|k| if k % 26 > 12 { 101.0 } else { 99.0 })
                .collect(),
        };
        let sheet = naves_core::water::wet::WaterSheet {
            water: "1#0".to_owned(),
            centre: (50.0, 50.0),
            along: (0.0, 1.0),
            half_length_m: 20.0,
            half_width_m: 10.0,
            surface_m: 100.0,
            slope: 0.0,
            bank: 0.0,
        };
        let mut surfaces = SurfaceGrid::from_fn(100, 1.0, |_, _| SurfaceClass::Meadow);
        paint_under_water(&mut surfaces, &[sheet], &ground);
        // under the water, under the part of the sheet that lies in the bank, and beside it
        assert_eq!(surfaces.at(45.0, 50.0), SurfaceClass::Rock);
        assert_eq!(surfaces.at(55.0, 50.0), SurfaceClass::Meadow);
        assert_eq!(surfaces.at(35.0, 50.0), SurfaceClass::Meadow);
        assert_eq!(surfaces.at(45.0, 75.0), SurfaceClass::Meadow);
    }

    #[test]
    fn a_lake_whose_edge_is_left_in_the_air_gets_no_water_and_is_told() {
        use naves_core::water::wet::WaterSheet;
        let ground = |height: f32| Heightmap {
            size: 26,
            cell_m: 4.0,
            h: (0..26 * 26)
                .map(|k| if k % 26 > 14 { height } else { 101.0 })
                .collect(),
        };
        let sheets = [("pond", 50.0), ("other", 20.0)].map(|(lake, x)| WaterSheet {
            water: lake.to_owned(),
            centre: (x, 50.0),
            along: (0.0, 1.0),
            half_length_m: 12.0,
            half_width_m: 12.0,
            surface_m: 100.0,
            slope: 0.0,
            bank: 0.0,
        });
        let lakes = BTreeSet::from(["pond", "other"]);
        // 0.3 m is a leak that is told, and the pond keeps its water
        let kept = hanging_lakes(&sheets, &lakes, &ground(99.7));
        assert!(kept.is_empty(), "{kept:?}");
        let left = hanging_lakes(&sheets, &lakes, &ground(97.5));
        assert_eq!(left.keys().collect::<Vec<_>>(), ["pond"]);
        let told = hanging_lake_finding(&left["pond"]);
        assert_eq!(told.rule, Rule::LakeLeftOut);
        assert!(
            told.message.contains("pond") && told.message.contains("2.5 m in the air"),
            "{}",
            told.message
        );
    }

    #[test]
    fn an_island_beside_a_road_a_track_a_lot_or_shaped_by_hand_stays() {
        use naves_core::lot::{Form, Surface};
        use naves_core::water::wet::WaterSheet;
        // two troughs along y with a ridge of one vertex at x = 100 between them, each with the water of the river
        let ground = Heightmap {
            size: 51,
            cell_m: 4.0,
            h: (0..51 * 51)
                .map(|k| match k % 51 {
                    25 => 100.7,
                    20..=30 => 98.0,
                    _ => 104.0,
                })
                .collect(),
        };
        let sheets = [88.0, 112.0].map(|x| WaterSheet {
            water: "w".to_owned(),
            centre: (x, 100.0),
            along: (0.0, 1.0),
            half_length_m: 90.0,
            half_width_m: 14.0,
            surface_m: 100.0,
            slope: 0.0,
            bank: 0.0,
        });
        let network = FlowNetwork {
            reaches: vec![naves_core::water::network::Reach {
                id: "w".to_owned(),
                class: WaterClass::River,
                points: vec![(100.0, 10.0), (100.0, 190.0)],
                channel: naves_core::corridor::Channel::of(WaterClass::River, None),
                nodes: [1, 2],
                in_area: false,
                downstream: None,
                steps: Vec::new(),
                culverts: Vec::new(),
                cut: false,
            }],
            lakes: Vec::new(),
            confluences: Vec::new(),
        };
        let strip = |from: f64, to: f64| RoadStrip {
            slots: Vec::new(),
            joints: vec![(100.0, from, 100.7), (100.0, to, 100.7)],
            bridge: Vec::new(),
            junction: Vec::new(),
            side_slope: Vec::new(),
            half_width: 2.0,
            rank: 0,
        };
        let mut roads = empty_roads();
        roads.profiles.strips = vec![strip(38.0, 42.0)];
        let outer = vec![
            (94.0, 114.0),
            (106.0, 114.0),
            (106.0, 126.0),
            (94.0, 126.0),
            (94.0, 114.0),
        ];
        roads.net.lots = Some(LotReport {
            surfaces: vec![LotSurface {
                group: 0,
                members: vec!["lot".to_owned()],
                polygons: vec![(outer, Vec::new())],
                surface: Surface {
                    at: (100.0, 120.0),
                    coeffs: [100.7, 0.0, 0.0, 0.0, 0.0, 0.0],
                    form: Form::Plane,
                    lambda: 1.0,
                },
            }],
            ..LotReport::default()
        });
        let track = [strip(78.0, 82.0)];
        // the row y = 160 is the user's: raised from the elevation data and left so by the build
        let mut dem = ground.clone();
        dem.h[40 * 51 + 25] = 98.0;
        let by_hand = shaped_by_hand(&dem, &ground, &ground, &ground);
        let mut dug = ground.clone();
        let built = built_beside_water(&roads, &track, &[], &ground);
        dig_river_islands(&network, &sheets, &built, &by_hand, &mut dug, &|_| {});
        let stays: Vec<u32> = (4..=46)
            .filter(|&row| dug.at(25, row).to_bits() == ground.at(25, row).to_bits())
            .map(|row| row * 4)
            .collect();
        assert_eq!(
            stays,
            [36, 40, 44, 76, 80, 84, 112, 116, 120, 124, 128, 160],
            "the road, the track, the lot with a cell around each, and the user's ground"
        );
    }

    #[test]
    fn ground_that_a_road_or_a_bed_shaped_again_is_not_the_users() {
        let map = |h: [f32; 4]| Heightmap {
            size: 2,
            cell_m: 4.0,
            h: h.to_vec(),
        };
        // untouched; raised by a ground edit; raised and then dug by a bed; raised by a finish edit
        let by_hand = shaped_by_hand(
            &map([1.0, 1.0, 1.0, 1.0]),
            &map([1.0, 2.0, 2.0, 1.0]),
            &map([1.0, 2.0, 0.0, 1.0]),
            &map([1.0, 2.0, 0.0, 3.0]),
        );
        assert_eq!(by_hand, [false, true, false, true]);
    }

    #[test]
    fn the_water_stays_where_the_pipes_of_a_culvert_fill_are_fitted() {
        use naves_core::water::aside::{Built, BuiltKind, step_aside};
        let mut fill = culvert_fill();
        fill.points = vec![(100.0, 200.0), (200.0, 200.0)];
        let graph = RoadGraph {
            stretches: vec![plain_stretch("road", true), fill],
            ..RoadGraph::default()
        };
        // a stream across the fill, with a road close beside it on both sides of the crossing
        let network = FlowNetwork {
            reaches: vec![naves_core::water::network::Reach {
                id: "w".to_string(),
                class: WaterClass::Stream,
                points: vec![(150.0, 50.0), (150.0, 350.0)],
                channel: naves_core::corridor::Channel::of(WaterClass::Stream, Some(3.0)),
                nodes: [1, 2],
                in_area: false,
                downstream: None,
                steps: Vec::new(),
                culverts: Vec::new(),
                cut: false,
            }],
            lakes: Vec::new(),
            confluences: Vec::new(),
        };
        let base = Heightmap {
            size: 128,
            cell_m: 4.0,
            h: vec![100.0; 128 * 128],
        };
        let road = |from: f64, to: f64| Built {
            line: vec![(155.0, from), (155.0, to)],
            half_m: 3.0,
            kind: BuiltKind::Ground,
        };
        let mut built = vec![road(80.0, 195.0), road(205.0, 320.0)];
        let across = |built: &[Built]| {
            let (moved, _) = step_aside(&network, &network, built, &base);
            let points = &moved.reaches[0].points;
            naves_core::roadnet::lines_cross_at(points, &[(0.0, 200.0), (400.0, 200.0)])[0].0
        };
        assert!(across(&built) < 149.0, "{}", across(&built));
        let decks: Vec<Built> = bridges_over_water(&graph).collect();
        assert_eq!(decks.len(), 1);
        built.extend(decks);
        assert!((across(&built) - 150.0).abs() < 1e-6, "{}", across(&built));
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

    /// A flat ground of 100 m, 64 vertices a side.
    fn flat_ground(height: f32) -> Heightmap {
        Heightmap {
            size: 64,
            cell_m: 5.0,
            h: vec![height; 64 * 64],
        }
    }

    /// A strip along x = `x` from y = 100 to y = 200 at `height`.
    /// The roads `roads` as the rail stage sees them, around the rail lines `lines`.
    fn rail_roads(
        roads: Vec<naves_core::railclear::Neighbour>,
        lines: &[Vec<(f64, f64)>],
    ) -> RailRoads {
        RailRoads {
            road_count: roads.len(),
            ids: (0..roads.len()).map(|i| format!("road{i}")).collect(),
            around: naves_core::railclear::Surroundings::new(
                roads,
                lines,
                naves_core::railclear::RAIL_ROAD_CLEARANCE_M,
            ),
            platforms: Vec::new(),
        }
    }

    /// A straight piece of track from `a` to `b`.
    fn track_piece(a: (f64, f64), b: (f64, f64)) -> naves_core::roadfit::FitPiece {
        let heading = (b.0 - a.0).atan2(b.1 - a.1);
        let pose = |p: (f64, f64)| naves_core::roadfit::Pose {
            x: p.0,
            y: p.1,
            heading,
        };
        naves_core::roadfit::FitPiece {
            model: "rail_tracke_8".to_string(),
            origin: pose((f64::midpoint(a.0, b.0), f64::midpoint(a.1, b.1))),
            start: pose(a),
            end: pose(b),
        }
    }

    /// A road along y = 0 from x = -100 to 100, 7 m wide.
    fn road_along_x() -> naves_core::railclear::Neighbour {
        naves_core::railclear::Neighbour {
            line: vec![(-100.0, 0.0), (100.0, 0.0)],
            half_width: 3.5,
            ends: [true, true],
        }
    }

    #[test]
    fn a_piece_is_on_a_road_where_its_centre_line_runs_inside_the_road_for_4_m_or_a_quarter_of_it()
    {
        // R65: the track's centre 4 m from the road's centre (half width 3.5) is beside the road, not on it; 3 m from it, it is
        let line = vec![(-50.0, 4.0), (50.0, 4.0)];
        let roads = rail_roads(vec![road_along_x()], std::slice::from_ref(&line));
        let beside = pieces_on_road(&[track_piece((-10.0, 4.0), (0.0, 4.0))], &line, &roads, &[]);
        assert_eq!(beside, vec![None]);
        let line = vec![(-50.0, 3.0), (50.0, 3.0)];
        let roads = rail_roads(vec![road_along_x()], std::slice::from_ref(&line));
        let on = pieces_on_road(&[track_piece((-10.0, 3.0), (0.0, 3.0))], &line, &roads, &[]);
        assert_eq!(on, vec![Some(0)]);
        // a piece of 25 m whose end runs 2 m into the road's surface is not on it
        let line = vec![(-50.0, 30.0), (0.0, 30.0), (20.0, 1.5)];
        let roads = rail_roads(vec![road_along_x()], std::slice::from_ref(&line));
        let corner = pieces_on_road(&[track_piece((0.0, 26.0), (20.0, 1.5))], &line, &roads, &[]);
        assert_eq!(corner, vec![None]);
    }

    #[test]
    fn a_piece_near_a_level_crossing_or_a_bridge_end_is_never_on_a_road() {
        // R65: a road on the track (y = 1) the whole way, a road across it at x = 0 and a rail bridge ending at x = 60: the pieces
        // within 15 m of the crossing or of the bridge's end stay; the one 30 m from both is on the road
        let line = vec![(-100.0, 0.0), (100.0, 0.0)];
        let along = naves_core::railclear::Neighbour {
            line: vec![(-100.0, 1.0), (100.0, 1.0)],
            half_width: 3.5,
            ends: [true, true],
        };
        let across = naves_core::railclear::Neighbour {
            line: vec![(0.0, -50.0), (0.0, 50.0)],
            half_width: 3.5,
            ends: [true, true],
        };
        let roads = rail_roads(vec![along, across], std::slice::from_ref(&line));
        let pieces = [
            track_piece((-40.0, 0.0), (-30.0, 0.0)),
            track_piece((-20.0, 0.0), (-10.0, 0.0)),
            track_piece((40.0, 0.0), (50.0, 0.0)),
        ];
        let found = pieces_on_road(&pieces, &line, &roads, &[(60.0, 0.0)]);
        assert_eq!(found, vec![Some(0), None, None]);
    }

    #[test]
    fn only_short_runs_on_a_road_and_runs_at_a_dead_end_are_left_out() {
        // R65: eight pieces of 10 m along x from a dead end at x = 0; a run of 2 at the dead end and a run of 3 in the middle are
        // left out, a run of 4 in the middle is kept and told with its metres
        let pieces: Vec<_> = (0..12)
            .map(|k| track_piece((f64::from(k) * 10.0, 0.0), (f64::from(k + 1) * 10.0, 0.0)))
            .collect();
        let on = [
            Some(0),
            Some(0),
            None,
            Some(1),
            Some(1),
            Some(1),
            None,
            Some(0),
            Some(0),
            Some(0),
            Some(0),
            None,
        ];
        let runs = on_road_runs(&pieces, &on, &[(0.0, 0.0)]);
        let got: Vec<(usize, usize, bool)> =
            runs.iter().map(|r| (r.first, r.last, r.left_out)).collect();
        assert_eq!(got, vec![(0, 1, true), (3, 5, true), (7, 10, false)]);
        assert!((runs[2].metres - 40.0).abs() < 1e-9, "{runs:?}");
        assert_eq!(runs[1].road, 1);
        // a run of 5 that reaches the line's dead end at x = 120 is left out
        let mut to_end = on;
        to_end[11] = Some(0);
        let at_end = on_road_runs(&pieces, &to_end, &[(120.0, 0.0)]);
        let got: Vec<(usize, usize, bool)> = at_end
            .iter()
            .map(|r| (r.first, r.last, r.left_out))
            .collect();
        assert_eq!(got, vec![(0, 1, true), (3, 5, true), (7, 11, true)]);
    }

    #[test]
    fn a_piece_left_out_on_a_road_is_kept_where_its_track_stands_over_1_m_off_the_road() {
        // R65: a piece of rail r left out on road "road" (rail_piece_on_road); where the solved track stands more than 1 m above
        // or below the road's surface there (a rail on a bank beside a road below it) the piece is kept after all
        let left_out = |road_height: f64| {
            let piece = rail_piece("r");
            let mut track = RailTrack {
                chains: vec![vec![piece.clone()]],
                ..RailTrack::default()
            };
            track.solved(vec![strip_at(
                vec![0],
                vec![(600.0, 590.0, 120.0), (600.0, 610.0, 120.0)],
            )]);
            track.on_road.insert(("r".to_string(), 0));
            track.left_out.insert(
                ("r".to_string(), 0),
                LeftOutPiece {
                    object: GeneratedObject {
                        id: ObjectId {
                            feature: "r".to_string(),
                            preset: "rail".to_string(),
                            slot: 0,
                        },
                        model: piece.model.clone(),
                        x: 600.0,
                        y: 600.0,
                        yaw: std::f64::consts::FRAC_PI_2,
                        scale: 1.0,
                    },
                    turned: false,
                    road: "road".to_string(),
                    samples: vec![(600.0, 595.0), (600.0, 600.0), (600.0, 605.0)],
                },
            );
            track.on_road_runs.push(OnRoadRun {
                stretch: "r".to_string(),
                road: 0,
                road_name: "road".to_string(),
                first: 0,
                last: 0,
                metres: 10.0,
                at: (600.0, 600.0),
                left_out: true,
                kept: 0,
            });
            let mut net = PlacedNetwork::default();
            let mut road = rail_piece("road");
            road.family = naves_core::catalog::Family::Asf3;
            net.roads.push(road);
            let strips = [strip_at(
                vec![0],
                vec![(600.0, 590.0, road_height), (600.0, 610.0, road_height)],
            )];
            track.keep_pieces_off_the_road_profile(&net, &strips);
            track
        };
        // 3.2 m above the road: kept
        let high = left_out(116.8);
        assert_eq!(high.objects.len(), 1);
        assert!(high.on_road.is_empty() && high.left_out.is_empty());
        assert_eq!(high.piece_count, 1);
        let found = high.on_road_findings(None);
        assert_eq!(found.len(), 1);
        assert!(found[0].message.contains("kept"), "{}", found[0].message);
        // 0.5 m: left out
        let low = left_out(119.5);
        assert_eq!(low.objects.len(), 0);
        assert_eq!(low.on_road.len(), 1);
        let found = low.on_road_findings(None);
        assert!(
            found[0].message.contains("left out"),
            "{}",
            found[0].message
        );
    }

    #[test]
    fn the_grid_solve_gets_no_bed_under_a_piece_left_out_on_a_road() {
        // R65: the grid solve reads the bed of a piece from its width (rules::half_width_of); a piece left out on a road has none,
        // so no bed rows are laid under it there
        let mut second = placed("r");
        second.slot.index = 1;
        let mut track = RailTrack {
            chains: vec![vec![placed("r"), second]],
            beds: vec![RailBed {
                stretch: "r".to_string(),
                points: vec![(0.0, 0.0), (0.0, 20.0)],
                width_m: 6.0,
                shaped: true,
                trackbed: false,
            }],
            ..RailTrack::default()
        };
        track.on_road.insert(("r".to_string(), 1));
        let widths: Vec<f64> = track.sized_chains()[0].iter().map(|p| p.width).collect();
        assert_eq!(widths.len(), 2);
        assert!(
            (widths[0] - 6.0).abs() < 1e-9 && widths[1].abs() < 1e-9,
            "{widths:?}"
        );
    }

    #[test]
    fn no_bed_is_shaped_under_a_piece_left_out_on_a_road() {
        // R64: the second of two pieces of track stands on a road and is left out (rail_piece_on_road); the bed under it would cut
        // the road (the beds rank above every road), so the bed ends with the first piece
        let mut second = placed("r");
        second.slot.index = 1;
        let mut track = RailTrack {
            chains: vec![vec![placed("r"), second]],
            beds: vec![RailBed {
                stretch: "r".to_string(),
                points: vec![(0.0, 0.0), (0.0, 20.0)],
                width_m: 5.0,
                shaped: true,
                trackbed: false,
            }],
            ..RailTrack::default()
        };
        let strips = vec![RoadStrip {
            slots: vec![0, 1],
            joints: vec![(0.0, 0.0, 1.0), (0.0, 10.0, 1.0), (0.0, 20.0, 1.0)],
            bridge: Vec::new(),
            junction: Vec::new(),
            side_slope: Vec::new(),
            half_width: 2.5,
            rank: naves_core::profile::RAIL_RANK,
        }];
        assert_eq!(track.bed_strips(&strips, true)[0].joints.len(), 3);
        track.on_road.insert(("r".to_string(), 1));
        let beds = track.bed_strips(&strips, true);
        assert_eq!(beds.len(), 1, "{beds:?}");
        assert_eq!(beds[0].joints.len(), 2, "{beds:?}");
    }

    fn line_strip(x: f64, height: f64, half_width: f64, rank: u8) -> RoadStrip {
        RoadStrip {
            slots: vec![0],
            joints: vec![(x, 100.0, height), (x, 200.0, height)],
            bridge: Vec::new(),
            junction: Vec::new(),
            side_slope: Vec::new(),
            half_width,
            rank,
        }
    }

    fn road_net(x: f64) -> PlacedNetwork {
        let pose = |y: f64| naves_core::roadfit::Pose { x, y, heading: 0.0 };
        let mut net = PlacedNetwork::default();
        net.roads.push(PlacedRoad {
            slot: naves_core::roadplace::Slot {
                stretch: "9:1-2".to_string(),
                index: 0,
            },
            kind: PlacedKind::Piece,
            family: naves_core::catalog::Family::Asf3,
            drivable: true,
            model: "m".to_string(),
            origin: pose(100.0),
            start: pose(100.0),
            end: pose(200.0),
            width: 7.0,
            scale: 1.0,
            abreast: 1,
        });
        net
    }

    /// The rail conflicts found for a road finding at `at`, with the terrain shaped to `shaped` and the road's own profile at
    /// `road_height`; the rail's bed (stretch `r:1-2`) is 10 m from the road at 104 m on ground of 100 m.
    fn conflicts_at(at: (f64, f64), shaped: f32, road_height: f64) -> Vec<Violation> {
        let beds = [line_strip(
            100.0,
            104.0,
            3.0,
            naves_core::profile::RAIL_RANK,
        )];
        let roads = [line_strip(110.0, road_height, 3.5, 3)];
        let (base, shaped) = (flat_ground(100.0), flat_ground(shaped));
        let net = road_net(110.0);
        let found = [Violation {
            rule: Rule::RoadNotDrivable,
            at,
            message: "Not drivable".to_string(),
        }];
        rail_bed_violations(
            &RailCheck {
                beds: &beds,
                ids: &["r:1-2".to_string()],
                net: &net,
                road_strips: &roads,
                base: &base,
                shaped: &shaped,
            },
            &found,
        )
        .into_iter()
        .filter(|v| v.rule == Rule::RoadRailConflict)
        .collect()
    }

    #[test]
    fn a_road_finding_on_ground_the_rail_holds_is_a_rail_conflict() {
        let found = conflicts_at((110.0, 150.0), 103.0, 100.0);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].message.contains("9:1-2") && found[0].message.contains("r:1-2"));
    }

    #[test]
    fn a_road_that_fails_for_its_own_reasons_is_no_rail_conflict() {
        // the terrain there is the road's own profile (it is steep or leans by itself), though the rail's slope reaches it
        assert_eq!(conflicts_at((110.0, 150.0), 102.0, 102.0).len(), 0);
        // the rail did not change the ground there
        assert_eq!(conflicts_at((110.0, 150.0), 100.0, 101.0).len(), 0);
    }

    #[test]
    fn a_finding_with_no_road_near_is_no_road_rail_conflict() {
        // two rails or held ground (no road within its reach): the finding stays what it was
        assert_eq!(conflicts_at((110.0, 190.0 + 80.0), 103.0, 100.0).len(), 0);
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
    fn what_is_left_of_an_earthwork_free_road_is_not_given_to_conform() {
        // the first part of the road, `1:1-2`, is gone; the second road's first part is, too
        let graph = RoadGraph {
            stretches: vec![
                plain_stretch("1:1-2/look1", false),
                plain_stretch("2:2-3/look1", true),
            ],
            crossings: Vec::new(),
        };
        let net = PlacedNetwork {
            roads: vec![placed("1:1-2/look1"), placed("2:2-3/look1")],
            ..PlacedNetwork::default()
        };
        let strips = [strip_on(0), strip_on(1)];
        let given = earthwork_strips(&strips, &net, &graph);
        assert_eq!(given[0].joints, Vec::new());
        assert_eq!(given[1], strips[1]);
        // a part that has earthwork keeps the pieces of the road on its earthwork: they do not tell the parts apart
        let mut mixed = graph;
        mixed.stretches.push(plain_stretch("1:1-2/look2", true));
        assert_eq!(earthwork_strips(&strips, &net, &mixed), strips);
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

    fn line_way(
        id: i64,
        kind: naves_core::features::FeatureKind,
        points: [(f64, f64); 2],
    ) -> Feature {
        Feature {
            id: format!("osm/way/{id}/0"),
            way_id: id,
            source: naves_core::features::Source::Osm,
            kind,
            points: points.to_vec(),
            nodes: vec![id * 10, id * 10 + 1],
        }
    }

    /// A rail along y = 600 and a road across it at x = 600, on a valley floor along the rail.
    fn road_over_a_rail() -> (RoadGraph, naves_core::roadnet::Rails, Heightmap) {
        let road = Feature {
            points: vec![(600.0, 100.0), (600.0, 1100.0)],
            ..way(
                2,
                naves_core::catalog::Family::Asf3,
                naves_core::features::Oneway::No,
                false,
            )
        };
        let rail = line_way(
            1,
            naves_core::features::FeatureKind::Rail {
                set: naves_core::catalog::Family::Rail,
                trackbed_only: false,
                bridge: false,
                tunnel: false,
                service: None,
                layer: 0,
                tracks: 1,
            },
            [(100.0, 600.0), (1100.0, 600.0)],
        );
        let (graph, rails) = split_rails(&build_graph(&[road, rail]));
        let mut h = Vec::new();
        for row in 0..120_u32 {
            for _ in 0..120_u32 {
                h.push(100.0 + 5.0 * (f32::from(u16::try_from(row).unwrap_or(0)) - 60.0).abs());
            }
        }
        (
            graph,
            rails,
            Heightmap {
                size: 120,
                cell_m: 10.0,
                h,
            },
        )
    }

    /// A road along y = 600 on the valley floor and a rail across it at x = 600, which climbs the valley's sides.
    fn rail_over_a_road() -> (RoadGraph, naves_core::roadnet::Rails, Heightmap) {
        let road = Feature {
            points: vec![(100.0, 600.0), (1100.0, 600.0)],
            ..way(
                2,
                naves_core::catalog::Family::Asf3,
                naves_core::features::Oneway::No,
                false,
            )
        };
        let rail = line_way(
            1,
            naves_core::features::FeatureKind::Rail {
                set: naves_core::catalog::Family::Rail,
                trackbed_only: false,
                bridge: false,
                tunnel: false,
                service: None,
                layer: 0,
                tracks: 1,
            },
            [(600.0, 100.0), (600.0, 1100.0)],
        );
        let (graph, rails) = split_rails(&build_graph(&[road, rail]));
        let mut h = Vec::new();
        for row in 0..120_u32 {
            for _ in 0..120_u32 {
                h.push(100.0 + 5.0 * (f32::from(u16::try_from(row).unwrap_or(0)) - 60.0).abs());
            }
        }
        (
            graph,
            rails,
            Heightmap {
                size: 120,
                cell_m: 10.0,
                h,
            },
        )
    }

    #[test]
    fn a_rail_over_a_road_that_is_no_bridge_gets_a_span_of_the_longest_bridge_over_it() {
        let catalog = naves_core::catalog::testing::synthetic_catalog();
        let (graph, rails, base) = rail_over_a_road();
        let nobody = |_: &naves_core::roadnet::Stretch| false;
        let spans = rail_separation_spans(&graph, &rails, &base, &[], &catalog, &[], &nobody);
        assert_eq!(spans.len(), 1, "{spans:?}");
        let span = &spans[0];
        assert_eq!(
            rails.stretches[span.stretch].family,
            naves_core::catalog::Family::Rail
        );
        // centred on the crossing, 500 m along the rail, as long as Rail_Bridge_40
        assert!(
            (f64::midpoint(span.from_m, span.to_m) - 500.0).abs() < 1.0
                && (span.to_m - span.from_m - 42.09).abs() < 0.01,
            "{span:?}"
        );
        // the cut makes a bridge stretch the rails' placement chains pieces on
        let cut = naves_core::roadnet::rails_with_bridge_spans(&rails, &spans);
        assert_eq!(cut.stretches.iter().filter(|s| s.bridge).count(), 1);
        let joined = join_rails(&graph, &cut);
        assert!(
            classify_crossings(&joined, &base, &[], &[])
                .iter()
                .any(|c| matches!(c, RailCrossing::RailOver { bridge: true, .. }))
        );
        // an abandoned line has no track to carry over
        assert_eq!(
            rail_separation_spans(&graph, &rails, &base, &[], &catalog, &[], &|_| true).len(),
            0
        );
        // on flat ground the crossing is level and nothing is spanned
        let flat = Heightmap {
            h: vec![100.0; base.h.len()],
            ..base
        };
        assert_eq!(
            rail_separation_spans(&graph, &rails, &flat, &[], &catalog, &[], &nobody).len(),
            0
        );
    }

    #[test]
    fn a_road_over_a_rail_that_is_no_bridge_gets_a_span_over_it() {
        let catalog = naves_core::catalog::testing::synthetic_catalog();
        let (graph, rails, base) = road_over_a_rail();
        let spans = separation_spans(&graph, &rails, &base, &[], &catalog, &[]);
        assert_eq!(spans.len(), 1, "{spans:?}");
        let span = &spans[0];
        assert_eq!(
            graph.stretches[span.stretch].family,
            naves_core::catalog::Family::Asf3
        );
        // centred on the crossing, 500 m along the road
        assert!(
            (f64::midpoint(span.from_m, span.to_m) - 500.0).abs() < 1.0 && span.to_m > span.from_m,
            "{span:?}"
        );
        // on flat ground the crossing is level and nothing is spanned
        let flat = Heightmap {
            h: vec![100.0; base.h.len()],
            ..base
        };
        assert_eq!(
            separation_spans(&graph, &rails, &flat, &[], &catalog, &[]).len(),
            0
        );
    }

    /// An abandoned line along y = 500 from x = 100 to x = 600 (stretch `1:1-2`).
    fn trackbed_line() -> naves_core::roadnet::Rails {
        let line = line_way(
            1,
            naves_core::features::FeatureKind::Rail {
                set: naves_core::catalog::Family::Rail,
                trackbed_only: true,
                bridge: false,
                tunnel: false,
                service: None,
                layer: 0,
                tracks: 1,
            },
            [(100.0, 500.0), (600.0, 500.0)],
        );
        split_rails(&build_graph(&[line])).1
    }

    #[test]
    fn a_trackbed_that_needs_a_large_cut_or_fill_is_interrupted_there() {
        let rails = trackbed_line();
        let id = rails.stretches[0].id.clone();
        // the profile climbs 20 m over the ground between x = 250 and x = 350 (a valley whose bridge is gone)
        let strip = strip_at(
            vec![0, 0, 0, 0],
            vec![
                (100.0, 500.0, 100.0),
                (250.0, 500.0, 100.0),
                (300.0, 500.0, 120.0),
                (350.0, 500.0, 120.0),
                (500.0, 500.0, 100.0),
            ],
        );
        let ground = Heightmap {
            size: 120,
            cell_m: 10.0,
            h: vec![100.0; 120 * 120],
        };
        let dry = |_: (f64, f64)| None;
        let (spans, found) = trackbed_cuts(
            &rails,
            &|_| true,
            std::slice::from_ref(&strip),
            std::slice::from_ref(&id),
            &ground,
            &dry,
        );
        assert_eq!(spans.len(), 1, "{spans:?}");
        // the run lies over 10 m from x = 275 to x = 425 (175 to 325 along the line), and 10 m more on both sides
        assert!(
            (spans[0].from_m - 165.0).abs() < 6.0 && (spans[0].to_m - 335.0).abs() < 6.0,
            "{spans:?}"
        );
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].rule, Rule::RailEarthworkLarge);
        assert!(found[0].message.contains(&id) && found[0].message.contains("20.0 m"));
        // an active line (not a trackbed) is never interrupted: it keeps its profile and only reports
        let (none, quiet) = trackbed_cuts(&rails, &|_| false, &[strip], &[id], &ground, &dry);
        assert!(none.is_empty() && quiet.is_empty());
    }

    #[test]
    fn placing_the_rails_again_keeps_the_count_of_widened_curves() {
        let first = RailTrack {
            widened_curves: 4,
            widen_unreached: 1,
            widen_max_move_m: 11.1,
            ..RailTrack::default()
        };
        let again = RailTrack::default();
        let kept = carry_widening(Some(first), again);
        assert_eq!((kept.widened_curves, kept.widen_unreached), (4, 1));
        assert!((kept.widen_max_move_m - 11.1).abs() < 1e-12);
        assert_eq!(carry_widening(None, RailTrack::default()).widened_curves, 0);
    }

    #[test]
    fn a_false_crossing_gets_no_block_no_barriers_and_a_conflict() {
        let catalog = naves_core::catalog::testing::synthetic_catalog();
        let road = Feature {
            points: vec![(100.0, 600.0), (1100.0, 600.0)],
            ..way(
                2,
                naves_core::catalog::Family::Asf3,
                naves_core::features::Oneway::No,
                false,
            )
        };
        let rail = line_way(
            1,
            naves_core::features::FeatureKind::Rail {
                set: naves_core::catalog::Family::Rail,
                trackbed_only: false,
                bridge: false,
                tunnel: false,
                service: None,
                layer: 0,
                tracks: 1,
            },
            [(100.0, 620.0), (1100.0, 620.0)],
        );
        let (graph, mut rails) = split_rails(&build_graph(&[road, rail]));
        // the rail runs beside the road (OpenStreetMap line); its widened curve swings across the road
        for stretch in &mut rails.stretches {
            rails
                .osm_lines
                .insert(stretch.id.clone(), stretch.points.clone());
            stretch.points = vec![
                (100.0, 620.0),
                (500.0, 620.0),
                (600.0, 580.0),
                (700.0, 620.0),
                (1100.0, 620.0),
            ];
        }
        let joined = join_rails(&graph, &rails);
        let crossings = classify_crossings(&joined, &level_ground(), &[], &[]);
        assert_eq!(crossings.len(), 0, "no crossing is classified");
        let rail_id = rails.stretches[0].id.clone();
        let mut track = RailTrack {
            chains: vec![vec![rail_piece(&rail_id)]],
            ..RailTrack::default()
        };
        track.set_crossings(&joined, &crossings, &catalog, None);
        assert_eq!(track.sites.len(), 0);
        assert_eq!(track.objects.len(), 0);
        let found = false_crossing_violations(&graph, &rails);
        assert_eq!(found.len(), 2, "one conflict for each false place");
        assert!(found.iter().all(|v| v.rule == Rule::RoadRailConflict
            && v.message.contains("runs beside")
            && v.message.contains(&rail_id)));
    }

    #[test]
    fn the_water_finding_of_a_cut_hides_the_rest_of_the_same_stretch_only() {
        let water = |stretch: &str, at: (f64, f64)| Violation {
            rule: Rule::RailInWater,
            at,
            message: format!("Railway {stretch} stands in water with no bridge over it"),
        };
        let cut = Violation {
            message: "abandoned railway stretch 1:1-2 stands in water with no bridge over it: its trackbed is \
                      interrupted there (no bed, no path)"
                .to_string(),
            ..water("1:1-2", (100.0, 100.0))
        };
        let kept = water_findings_not_reported(
            &[cut],
            vec![
                water("1:1-2", (101.0, 100.0)),
                water("9:3-4", (101.0, 100.0)),
                water("1:1-2", (400.0, 100.0)),
            ],
        );
        let ids: Vec<(String, f64)> = kept.iter().map(|v| (v.message.clone(), v.at.0)).collect();
        assert_eq!(kept.len(), 2, "{ids:?}");
        assert!(kept[0].message.contains("9:3-4") && kept[1].message.contains("1:1-2"));
    }

    #[test]
    fn an_interrupted_or_bridge_trackbed_is_not_counted_as_trackbed() {
        let mut rails = trackbed_line();
        let tags = |_: &naves_core::roadnet::Stretch| (true, false, 1_u8);
        let mut track = RailTrack::default();
        add_beds(&mut track, &rails, &tags);
        assert!((track.trackbed_m - 500.0).abs() < 1e-6);
        rails.stretches[0].bridge = true;
        let mut cut = RailTrack::default();
        add_beds(&mut cut, &rails, &tags);
        assert!(cut.trackbed_m.abs() < 1e-9);
    }

    #[test]
    fn a_trackbed_in_water_is_interrupted_and_reported() {
        let rails = trackbed_line();
        let ground = flat_ground(100.0);
        // a river across the line between x = 300 and x = 340
        let water = |p: (f64, f64)| {
            (300.0..=340.0)
                .contains(&p.0)
                .then_some(UnderTrackbed::Water)
        };
        let (spans, found) = trackbed_cuts(&rails, &|_| true, &[], &[], &ground, &water);
        assert_eq!(spans.len(), 1, "{spans:?}");
        // the run, from x = 300 to x = 340 (200 to 240 along the line), and 10 m more on both sides
        assert!(
            (spans[0].from_m - 190.0).abs() < 1.0 && (spans[0].to_m - 250.0).abs() < 1.0,
            "{spans:?}"
        );
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].rule, Rule::RailInWater);
        // the bed of a river interrupts it the same way, and is told as what it is
        let river = |p| water(p).map(|_| UnderTrackbed::RiverBed);
        let (same, found) = trackbed_cuts(&rails, &|_| true, &[], &[], &ground, &river);
        assert_eq!(same, spans);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].rule, Rule::TrackbedGivesWay);
        assert!(found[0].message.contains("lies in the bed of a river"));
        let dry = |_: (f64, f64)| None;
        assert_eq!(
            trackbed_cuts(&rails, &|_| true, &[], &[], &ground, &dry)
                .0
                .len(),
            0
        );
    }

    /// A piece of the rail stretch `stretch` (what the strips' slots index).
    fn rail_piece(stretch: &str) -> PlacedRoad {
        let pose = naves_core::roadfit::Pose {
            x: 600.0,
            y: 600.0,
            heading: std::f64::consts::FRAC_PI_2,
        };
        PlacedRoad {
            slot: naves_core::roadplace::Slot {
                stretch: stretch.to_string(),
                index: 0,
            },
            kind: PlacedKind::Piece,
            family: naves_core::catalog::Family::Rail,
            drivable: false,
            model: "m".to_string(),
            origin: pose,
            start: pose,
            end: pose,
            width: 6.0,
            scale: 1.0,
            abreast: 1,
        }
    }

    fn strip_at(slots: Vec<usize>, joints: Vec<(f64, f64, f64)>) -> RoadStrip {
        RoadStrip {
            slots,
            joints,
            bridge: Vec::new(),
            junction: Vec::new(),
            side_slope: Vec::new(),
            half_width: 3.0,
            rank: naves_core::profile::RAIL_RANK,
        }
    }

    #[test]
    fn a_track_that_starts_at_the_end_of_a_bridge_starts_at_its_height() {
        // R57: the bridge ends one strip (its rigid deck), the track after it starts another a few centimetres away (a join the fit
        // could not make pose to pose); the grid leaves that first joint free, so it is put at the bridge's end
        let mut bridge = strip_at(vec![0], vec![(0.0, 0.0, 10.0), (20.0, 0.0, 10.6)]);
        bridge.bridge = vec![true];
        let after = strip_at(
            vec![1, 1],
            vec![(20.2, 0.1, 10.2), (40.0, 0.0, 10.7), (60.0, 0.0, 11.0)],
        );
        let far = strip_at(vec![2], vec![(21.0, 0.0, 9.0), (40.0, 5.0, 9.0)]);
        let mut strips = vec![bridge.clone(), after, far.clone()];
        starts_on_bridge_ends(&mut strips);
        assert!(
            (strips[1].joints[0].2 - 10.6).abs() < 1e-9,
            "{:?}",
            strips[1]
        );
        assert!((strips[1].joints[1].2 - 10.7).abs() < 1e-9);
        assert_eq!(strips[0], bridge, "the bridge stays");
        assert_eq!(strips[2], far, "a start a metre away is no join");
    }

    fn level_ground() -> Heightmap {
        Heightmap {
            size: 120,
            cell_m: 10.0,
            h: vec![100.0; 120 * 120],
        }
    }

    #[test]
    fn the_crossing_objects_follow_the_sites_and_are_made_again_on_new_strips() {
        let catalog = naves_core::catalog::testing::synthetic_catalog();
        let (graph, rails, _) = road_over_a_rail();
        let joined = join_rails(&graph, &rails);
        let crossings = classify_crossings(&joined, &level_ground(), &[], &[]);
        let rail = rails.stretches[0].id.clone();
        let mut track = RailTrack {
            chains: vec![vec![rail_piece(&rail)]],
            ..RailTrack::default()
        };
        track.set_crossings(&joined, &crossings, &catalog, None);
        // no solved strip, no object
        assert_eq!(track.sites.len(), 1);
        assert_eq!(track.objects.len(), 0);
        let strip = |height: f64| {
            strip_at(
                vec![0],
                vec![(500.0, 600.0, height), (700.0, 600.0, height)],
            )
        };
        track.solved(vec![strip(120.0)]);
        // a block and, on a road of class tertiary, two barriers
        assert_eq!(track.objects.len(), 3, "{:?}", track.objects);
        assert!(
            track
                .levels
                .values()
                .all(|l| (l.height - 120.0).abs() < 1e-9)
        );
        // solved again: the objects are replaced, not doubled
        track.solved(vec![strip(110.0)]);
        assert_eq!(track.objects.len(), 3);
        assert!(
            track
                .levels
                .values()
                .all(|l| (l.height - 110.0).abs() < 1e-9)
        );
    }

    #[test]
    fn a_solved_piece_steeper_than_the_limit_is_a_rail_grade_finding_in_every_solve() {
        // a piece of 100 m that the solve left 27 % steep (a bridge model over a dip read back from the terrain) is told, one that
        // keeps the limit is not; the finding reads the pieces, so it does not depend on which solve made them
        let steep = |rise: f64| {
            let mut track = RailTrack {
                chains: vec![vec![rail_piece("1:2-3")]],
                ..RailTrack::default()
            };
            track.solved(vec![strip_at(
                vec![0],
                vec![(500.0, 600.0, 100.0), (600.0, 600.0, 100.0 + rise)],
            )]);
            track.check_grades(0.04, &[]);
            track.violations
        };
        let found = steep(27.0);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].rule, Rule::RailGrade);
        assert_eq!(steep(3.0).len(), 0);
    }

    #[test]
    fn a_steep_piece_the_grid_solve_told_already_is_told_once() {
        // the grid solve tells a rail grade once per square of 50 m; a solved piece in a square it told is not told again, one
        // in another square is
        let told = |at: (f64, f64)| {
            let mut track = RailTrack {
                chains: vec![vec![rail_piece("1:2-3")]],
                ..RailTrack::default()
            };
            track.solved(vec![strip_at(
                vec![0],
                vec![(500.0, 600.0, 100.0), (600.0, 600.0, 127.0)],
            )]);
            track.check_grades(0.04, &[at]);
            track.violations
        };
        assert_eq!(told((620.0, 630.0)).len(), 0);
        assert_eq!(told((700.0, 600.0)).len(), 1);
    }

    #[test]
    fn a_signal_too_far_from_its_moved_line_is_told() {
        use naves_core::railgraph::{LostPoint, RailPointKind};
        let lost = |kind| LostPoint {
            node: 7,
            kind,
            point: (1.0, 2.0),
            moved_m: 30.0,
        };
        let found =
            lost_point_findings(&[lost(RailPointKind::Signal), lost(RailPointKind::Switch)]);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].rule, Rule::RailPointLost);
        assert_eq!(found[0].at, (1.0, 2.0));
        assert!(found[0].message.contains("30.0 m"), "{}", found[0].message);
    }

    #[test]
    fn a_push_that_breaks_the_track_is_dropped_with_the_pushes_of_the_stretches_joined_to_it() {
        let line = |stretch: &str, broken: Option<f64>| naves_core::roadplace::RailLine {
            stretch: stretch.to_string(),
            outcome: Ok(naves_core::roadplace::RailPlaced {
                set: Family::Rail,
                pieces: Vec::new(),
                gap_m: 0.0,
                max_deviation_m: 0.0,
                closed: true,
                end: naves_core::roadfit::Pose {
                    x: 0.0,
                    y: 0.0,
                    heading: 0.0,
                },
                bridge: None,
            }),
            reversed: false,
            ends_line: false,
            broken_join: broken.map(|gap| ((f64::from(stretch.as_bytes()[0]), 0.0), gap)),
            branch: false,
            after_turnout: false,
            ties: Vec::new(),
            plain_switch: None,
            turnout_ties: Vec::new(),
            map_edge_end: false,
        };
        let base = road_over_a_rail().1.stretches[0].clone();
        let stretch = |id: &str, start: i64, end: i64| naves_core::roadnet::Stretch {
            id: id.to_string(),
            start,
            end,
            ..base.clone()
        };
        // a - b - c in a line, d on its own; d is broken with and without the moves, b only with them
        let stretches = vec![
            stretch("1:1-2", 1, 2),
            stretch("2:2-3", 2, 3),
            stretch("3:3-4", 3, 4),
            stretch("4:7-8", 7, 8),
        ];
        let plain = vec![
            line("1:1-2", None),
            line("2:2-3", None),
            line("3:3-4", None),
            line("4:7-8", Some(0.6)),
        ];
        let mut pushed = plain.clone();
        pushed[1] = line("2:2-3", Some(0.4));
        let mut left_out = plain.clone();
        left_out[2].outcome = Err(naves_core::roadplace::RailLeftOut {
            at: (0.0, 0.0),
            reason: String::new(),
            bridge: false,
        });
        let closure = |_: Family| 0.05;
        assert_eq!(
            broken_by_pushes(&plain, &pushed, &stretches, &closure, 1),
            ["1:1-2", "2:2-3", "3:3-4"].map(String::from).into()
        );
        assert_eq!(
            broken_by_pushes(&plain, &left_out, &stretches, &closure, 1),
            ["2:2-3", "3:3-4"].map(String::from).into()
        );
        assert!(broken_by_pushes(&plain, &plain, &stretches, &closure, 1).is_empty());
        // d is broken in both fits, but its gap is wider with the moves (by more than 5 cm): that counts, a few centimetres do not
        let mut worse = plain.clone();
        worse[3] = line("4:7-8", Some(0.96));
        assert_eq!(
            broken_by_pushes(&plain, &worse, &stretches, &closure, 1),
            ["4:7-8"].map(String::from).into()
        );
        let mut alike = plain.clone();
        alike[3] = line("4:7-8", Some(0.63));
        assert!(broken_by_pushes(&plain, &alike, &stretches, &closure, 1).is_empty());
        // the moves that break a stretch may lie further along its line: two joins away, and the whole line
        let mut far = plain.clone();
        far[0] = line("1:1-2", Some(0.4));
        assert_eq!(
            broken_by_pushes(&plain, &far, &stretches, &closure, 1),
            ["1:1-2", "2:2-3"].map(String::from).into()
        );
        assert_eq!(
            broken_by_pushes(&plain, &far, &stretches, &closure, 2),
            ["1:1-2", "2:2-3", "3:3-4"].map(String::from).into()
        );
        assert_eq!(
            broken_by_pushes(&plain, &far, &stretches, &closure, usize::MAX),
            ["1:1-2", "2:2-3", "3:3-4"].map(String::from).into()
        );
    }

    #[test]
    fn a_stretch_that_ends_at_the_edge_of_the_map_is_no_closure_finding() {
        let cut = naves_core::roadplace::RailLine {
            stretch: "1:-5-3".to_string(),
            outcome: Err(naves_core::roadplace::RailLeftOut {
                at: (0.0, 0.0),
                reason: String::new(),
                bridge: false,
            }),
            reversed: false,
            ends_line: true,
            broken_join: None,
            branch: false,
            after_turnout: false,
            ties: Vec::new(),
            plain_switch: None,
            turnout_ties: Vec::new(),
            map_edge_end: true,
        };
        let open = naves_core::roadplace::RailLine {
            map_edge_end: false,
            ..cut.clone()
        };
        let placed = naves_core::roadplace::RailPlaced {
            set: naves_core::catalog::Family::Rail,
            pieces: Vec::new(),
            gap_m: 0.5,
            max_deviation_m: 0.0,
            closed: false,
            end: naves_core::roadfit::Pose {
                x: 1.0,
                y: 2.0,
                heading: 0.0,
            },
            bridge: None,
        };
        assert!(closure_miss(&cut.stretch, (cut.ends_line, cut.map_edge_end), &placed).is_none());
        assert!(
            closure_miss(&open.stretch, (open.ends_line, open.map_edge_end), &placed).is_some()
        );
    }

    #[test]
    fn the_point_objects_have_their_own_slots_and_are_made_again_on_new_strips() {
        let catalog = naves_core::catalog::testing::synthetic_catalog();
        let (graph, rails, _) = road_over_a_rail();
        let joined = join_rails(&graph, &rails);
        let crossings = classify_crossings(&joined, &level_ground(), &[], &[]);
        let rail = rails.stretches[0].id.clone();
        let mut track = RailTrack {
            chains: vec![vec![rail_piece(&rail)]],
            ..RailTrack::default()
        };
        let signal = naves_core::railgraph::RailNode {
            id: 99,
            point: (550.0, 600.0),
            tags: BTreeMap::from([("railway".to_string(), "signal".to_string())]),
        };
        track.set_points(&joined, &[signal], &[], &[]);
        track.set_crossings(&joined, &crossings, &catalog, None);
        // no solved strip, no object
        assert_eq!(track.objects.len(), 0);
        let strip = |height: f64| {
            strip_at(
                vec![0],
                vec![(500.0, 600.0, height), (700.0, 600.0, height)],
            )
        };
        track.solved(vec![strip(120.0)]);
        // the crossing's block and two barriers, and the signal in its own slot range
        assert_eq!(track.objects.len(), 4, "{:?}", track.objects);
        let signals: Vec<_> = track
            .objects
            .iter()
            .filter(|o| o.model == naves_core::rail::SIGNAL_MODEL)
            .collect();
        assert_eq!(signals.len(), 1);
        assert_eq!(signals[0].id.slot, naves_core::rail::POINT_SLOT_BASE);
        let signal_id = signals[0].id.clone();
        assert!(track.levels.contains_key(&signal_id));
        // solved again: replaced, not doubled, at the new height
        track.solved(vec![strip(110.0)]);
        assert_eq!(track.objects.len(), 4);
        assert!((track.levels[&signal_id].height - 110.0).abs() < 1e-9);
    }

    #[test]
    fn a_stretch_that_runs_against_its_way_is_marked_reversed() {
        let (graph, rails, _) = road_over_a_rail();
        let joined = join_rails(&graph, &rails);
        let rail_way = line_way(
            1,
            naves_core::features::FeatureKind::Rail {
                set: naves_core::catalog::Family::Rail,
                trackbed_only: false,
                bridge: false,
                tunnel: false,
                service: None,
                layer: 0,
                tracks: 1,
            },
            [(100.0, 600.0), (1100.0, 600.0)],
        );
        let against = Feature {
            points: vec![(1100.0, 600.0), (100.0, 600.0)],
            ..rail_way.clone()
        };
        let reversed_of = |features: &[Feature]| {
            let mut track = RailTrack::default();
            track.set_points(&joined, &[], &[], features);
            let rail = joined
                .stretches
                .iter()
                .position(|s| s.family == naves_core::catalog::Family::Rail)
                .unwrap();
            let line = track.point_lines[rail].clone();
            assert!(line.rail && !line.small);
            // the road is no rail line
            assert_eq!(track.point_lines.iter().filter(|l| l.rail).count(), 1);
            line.reversed
        };
        // the stretch runs one way or the other, the way's direction decides
        assert_ne!(reversed_of(&[rail_way]), reversed_of(&[against]));
        assert!(!reversed_of(&[]), "no feature: not reversed");
    }

    #[test]
    fn a_tie_that_was_not_kept_is_reported_and_gets_no_block() {
        let catalog = naves_core::catalog::testing::synthetic_catalog();
        let (graph, rails, _) = road_over_a_rail();
        let joined = join_rails(&graph, &rails);
        let crossings = classify_crossings(&joined, &level_ground(), &[], &[]);
        let (rail, road) = (rails.stretches[0].id.clone(), graph.stretches[0].id.clone());
        let mut track = RailTrack {
            chains: vec![vec![rail_piece(&rail)]],
            ..RailTrack::default()
        };
        track.solved(vec![strip_at(
            vec![0],
            vec![(500.0, 600.0, 120.0), (700.0, 600.0, 120.0)],
        )]);
        let mut net = PlacedNetwork::default();
        let mut piece = rail_piece(&road);
        piece.family = naves_core::catalog::Family::Asf3;
        net.roads.push(piece);
        let road_strip = |height: f64| {
            strip_at(
                vec![0],
                vec![(600.0, 500.0, height), (600.0, 700.0, height)],
            )
        };
        // 0.5 m off the top of the block: a step
        let apart = [road_strip(120.5 + naves_core::rail::crossing_rise_m(false))];
        track.set_crossings(&joined, &crossings, &catalog, Some((&net, &apart)));
        assert_eq!(track.sites.len(), 0);
        assert_eq!(track.objects.len(), 0);
        let steps: Vec<_> = track
            .violations
            .iter()
            .filter(|v| v.rule == Rule::RailLevelCrossingStep)
            .collect();
        assert_eq!(steps.len(), 1, "{:?}", track.violations);
        assert!(steps[0].message.contains("0.50 m"), "{}", steps[0].message);
        // within 0.1 m: kept, and the report is gone
        let kept = [road_strip(
            120.05 + naves_core::rail::crossing_rise_m(false),
        )];
        track.set_crossings(&joined, &crossings, &catalog, Some((&net, &kept)));
        assert_eq!(track.objects.len(), 3);
        assert!(
            track
                .violations
                .iter()
                .all(|v| v.rule != Rule::RailLevelCrossingStep)
        );
        // a road strip of another stretch is not the road
        let mut other = net.clone();
        other.roads[0].slot.stretch = "other".to_string();
        track.set_crossings(&joined, &crossings, &catalog, Some((&other, &apart)));
        assert_eq!(track.objects.len(), 3, "no road height, no check");
    }

    #[test]
    fn the_rail_height_is_read_from_its_own_stretch() {
        // the strips of another rail close by are not the rail of the crossing
        let strips = [
            strip_at(vec![0], vec![(0.0, 0.0, 50.0), (100.0, 0.0, 50.0)]),
            strip_at(vec![1], vec![(0.0, 2.0, 70.0), (100.0, 2.0, 70.0)]),
        ];
        let names = ["near", "far"];
        let stretch = |slot: usize| names.get(slot).copied();
        assert_eq!(
            height_on(&strips, &stretch, "near", (50.0, 1.9)),
            Some(50.0)
        );
        assert_eq!(height_on(&strips, &stretch, "far", (50.0, 0.0)), Some(70.0));
        assert_eq!(height_on(&strips, &stretch, "none", (50.0, 0.0)), None);
    }

    #[test]
    fn a_crossing_in_a_junction_piece_gets_no_block_and_no_span() {
        let catalog = naves_core::catalog::testing::synthetic_catalog();
        // the valley would make the road a bridge over the rail
        let (graph, rails, valley) = road_over_a_rail();
        assert_eq!(
            separation_spans(&graph, &rails, &valley, &[], &catalog, &[]).len(),
            1
        );
        let piece = Junction {
            at: (600.0, 606.0),
            kind: JunctionKind::Piece,
            ground: 100.0,
            height: 100.0,
            rank: 1,
            patch_m: 12.0,
            stretches: BTreeSet::new(),
            lower: BTreeSet::new(),
            gradient: (0.0, 0.0),
            tilt_axis: None,
            tilt_cap: 0.0,
            fixed: false,
        };
        let pieces = [piece];
        assert_eq!(
            separation_spans(&graph, &rails, &valley, &[], &catalog, &pieces).len(),
            0
        );
        let joined = join_rails(&graph, &rails);
        let crossings = classify_crossings(&joined, &valley, &[], &pieces);
        assert!(matches!(
            crossings[..],
            [RailCrossing::Level { junction: true, .. }]
        ));
        let mut track = RailTrack::default();
        track.set_crossings(&joined, &crossings, &catalog, None);
        assert_eq!(track.sites.len(), 0);
    }

    /// A track at y = 600 on `rail_height` with the road strip at x = 600 on `road_height`, and the network of that road.
    fn tie_case(
        graph: &RoadGraph,
        rails: &naves_core::roadnet::Rails,
        rail_height: f64,
    ) -> (RailTrack, PlacedNetwork) {
        let rail = rails.stretches[0].id.clone();
        let mut track = RailTrack {
            chains: vec![vec![rail_piece(&rail)]],
            ..RailTrack::default()
        };
        track.solved(vec![strip_at(
            vec![0],
            vec![(500.0, 600.0, rail_height), (700.0, 600.0, rail_height)],
        )]);
        let mut net = PlacedNetwork::default();
        let mut piece = rail_piece(&graph.stretches[0].id);
        piece.family = naves_core::catalog::Family::Asf3;
        net.roads.push(piece);
        (track, net)
    }

    fn road_strip_at(height: f64) -> RoadStrip {
        strip_at(
            vec![0],
            vec![(600.0, 500.0, height), (600.0, 700.0, height)],
        )
    }

    #[test]
    fn a_broken_tie_inside_a_junction_piece_is_reported_too() {
        let catalog = naves_core::catalog::testing::synthetic_catalog();
        let (graph, rails, valley) = road_over_a_rail();
        let joined = join_rails(&graph, &rails);
        let piece = Junction {
            at: (600.0, 606.0),
            kind: JunctionKind::Piece,
            ground: 100.0,
            height: 100.0,
            rank: 1,
            patch_m: 12.0,
            stretches: BTreeSet::new(),
            lower: BTreeSet::new(),
            gradient: (0.0, 0.0),
            tilt_axis: None,
            tilt_cap: 0.0,
            fixed: false,
        };
        let crossings = classify_crossings(&joined, &valley, &[], &[piece]);
        let (mut track, net) = tie_case(&graph, &rails, 120.0);
        let heads = naves_core::rail::RAIL_HEAD_ABOVE_PROFILE_M;
        // the road at the rail's profile: 0.445 m below the rail heads, a ridge (R58)
        let apart = [road_strip_at(120.0)];
        track.set_crossings(&joined, &crossings, &catalog, Some((&net, &apart)));
        let steps = |t: &RailTrack| {
            t.violations
                .iter()
                .filter(|v| v.rule == Rule::RailLevelCrossingStep)
                .count()
        };
        assert_eq!(steps(&track), 1, "{:?}", track.violations);
        assert_eq!(track.sites.len(), 0);
        // kept (the road at the rail heads: no block inside a junction piece): no finding, and still no block
        let kept = [road_strip_at(120.0 + heads)];
        track.set_crossings(&joined, &crossings, &catalog, Some((&net, &kept)));
        assert_eq!(steps(&track), 0);
        assert_eq!(track.sites.len(), 0);
        // the grid ties road and rail at one height: the road is humped to the rail heads at the crossing, within 2 cm
        let (humped, ground) = track.crossing_humps(&net, &[road_strip_at(120.0)]);
        let top = humped[0]
            .joints
            .iter()
            .map(|j| j.2)
            .fold(f64::MIN, f64::max);
        assert!((top - 120.0 - heads).abs() < 0.02, "{humped:?}");
        assert_ne!(ground.len(), 0);
        assert_eq!(steps(&track), 0, "{:?}", track.violations);
    }

    #[test]
    fn the_ties_are_read_again_on_the_heights_of_the_grid_solve() {
        let catalog = naves_core::catalog::testing::synthetic_catalog();
        let (graph, rails, _) = road_over_a_rail();
        let joined = join_rails(&graph, &rails);
        let crossings = classify_crossings(&joined, &level_ground(), &[], &[]);
        let (mut track, net) = tie_case(&graph, &rails, 120.0);
        let joint = [road_strip_at(
            120.0 + naves_core::rail::crossing_rise_m(false),
        )];
        track.set_crossings(&joined, &crossings, &catalog, Some((&net, &joint)));
        assert_eq!(track.objects.len(), 3);
        // the grid solve left a step: the finding appears and the block goes
        let grid = [road_strip_at(121.0)];
        track.check_ties(Some((&net, &grid)));
        assert_eq!(track.objects.len(), 0);
        assert_eq!(
            track
                .violations
                .iter()
                .filter(|v| v.rule == Rule::RailLevelCrossingStep)
                .count(),
            1
        );
        // and a later result without one brings the block back and removes the finding
        track.check_ties(Some((&net, &joint)));
        assert_eq!(track.objects.len(), 3);
        assert_eq!(track.violations.len(), 0);
    }

    #[test]
    fn the_grid_humps_only_the_crossings_that_keep_their_block() {
        // R57: the grid solve left the road 1 m above the rail at the crossing: the tie is broken, so no block, no hump of the road
        // over the buried rails and no ground shaped to one; a crossing whose tie holds gets its hump
        let catalog = naves_core::catalog::testing::synthetic_catalog();
        let (graph, rails, _) = road_over_a_rail();
        let joined = join_rails(&graph, &rails);
        let crossings = classify_crossings(&joined, &level_ground(), &[], &[]);
        let (mut track, net) = tie_case(&graph, &rails, 120.0);
        let joint = [road_strip_at(
            120.0 + naves_core::rail::crossing_rise_m(false),
        )];
        track.set_crossings(&joined, &crossings, &catalog, Some((&net, &joint)));
        assert_eq!(track.sites.len(), 1);
        let broken = [road_strip_at(121.0)];
        let (humped, ground) = track.crossing_humps(&net, &broken);
        assert_eq!(humped, broken.to_vec());
        assert!(ground.is_empty(), "{ground:?}");
        assert_eq!(track.sites.len(), 0);
        let steps = track
            .violations
            .iter()
            .filter(|v| v.rule == Rule::RailLevelCrossingStep)
            .count();
        assert_eq!(steps, 1, "{:?}", track.violations);
        // held at one height by the grid: humped, and the block stays
        let held = [road_strip_at(120.0)];
        let (humped, ground) = track.crossing_humps(&net, &held);
        assert_ne!(humped, held.to_vec());
        assert_ne!(ground.len(), 0);
        assert_eq!(track.sites.len(), 1);
    }

    fn oblique(degrees: f64) -> CrossingSite {
        CrossingSite {
            rail: "r".to_string(),
            small: false,
            at: (500.0, 500.0),
            rail_heading: std::f64::consts::FRAC_PI_2,
            road_heading: std::f64::consts::FRAC_PI_2 + degrees.to_radians(),
            road_width: 7.0,
            barrier: true,
        }
    }

    #[test]
    fn barriers_stand_clear_of_the_track_at_any_crossing_angle() {
        for degrees in [90.0, 60.0, 30.0, 20.0, -30.0] {
            let site = oblique(degrees);
            let spots = barrier_spots(&site);
            // the track runs east along y = 500: the distance from it is the offset in y
            let offsets: Vec<f64> = spots.iter().map(|(p, _)| p.1 - 500.0).collect();
            for offset in &offsets {
                assert!(
                    offset.abs() >= naves_core::rail::BARRIER_CLEAR_M - 1e-6,
                    "{degrees} degrees: {offsets:?}"
                );
            }
            assert!(
                offsets[0] * offsets[1] < 0.0,
                "{degrees} degrees: {offsets:?}"
            );
        }
    }

    #[test]
    fn the_block_covers_the_road_along_the_track() {
        // a 7 m road across fits the short block; the same road at 30 degrees covers 14 m of track
        let rail = "r".to_string();
        for (degrees, model) in [
            (90.0, naves_core::rail::CROSSING_BLOCK_10),
            (30.0, naves_core::rail::CROSSING_BLOCK_25),
        ] {
            let mut track = RailTrack {
                chains: vec![vec![rail_piece(&rail)]],
                sites: vec![CrossingSite {
                    rail: rail.clone(),
                    ..oblique(degrees)
                }],
                ..RailTrack::default()
            };
            track.solved(vec![strip_at(
                vec![0],
                vec![(400.0, 500.0, 100.0), (600.0, 500.0, 100.0)],
            )]);
            assert_eq!(track.objects[0].model, model, "{degrees}");
        }
    }

    /// A bridge of 100 m along x = 50 from y = 0, placed with the synthetic catalog.
    fn bridge_lines() -> (
        Vec<naves_core::roadplace::RailLine>,
        Vec<naves_core::roadnet::Stretch>,
    ) {
        let rail = line_way(
            1,
            naves_core::features::FeatureKind::Rail {
                set: naves_core::catalog::Family::Rail,
                trackbed_only: false,
                bridge: true,
                tunnel: false,
                service: None,
                layer: 1,
                tracks: 1,
            },
            [(50.0, 0.0), (50.0, 100.0)],
        );
        let graph = build_graph(&[rail]);
        let lines = naves_core::roadplace::place_rail_lines(
            &naves_core::catalog::testing::synthetic_catalog(),
            &graph.stretches,
            &|_| false,
            &|_| false,
        );
        (lines, graph.stretches)
    }

    #[test]
    fn pieces_beyond_the_map_edge_are_left_out_and_reported_as_a_gap() {
        let (mut lines, stretches) = bridge_lines();
        let pieces =
            |l: &[naves_core::roadplace::RailLine]| l[0].outcome.as_ref().unwrap().pieces.len();
        let all = pieces(&lines);
        assert!(all >= 3, "{all}");
        let last = lines[0]
            .outcome
            .as_ref()
            .unwrap()
            .pieces
            .last()
            .unwrap()
            .end;
        // the map ends before the last piece does: the pieces from the first one that crosses the edge go
        let map_m = last.y - 5.0;
        let (found, clipped) = clip_to_map(&mut lines, map_m, &stretches);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].rule, Rule::RailGap);
        assert!(
            found[0].message.contains("edge of the map"),
            "{}",
            found[0].message
        );
        assert!(clipped.contains(&lines[0].stretch));
        let kept = lines[0].outcome.as_ref().unwrap();
        assert!(kept.pieces.len() < all);
        assert!(
            kept.pieces
                .iter()
                .all(|p| p.origin.y <= map_m + 1e-6 && p.end.y <= map_m + EDGE_SLACK_M)
        );
        // the stretch ends where its last kept piece does, short of its line, and is not closed
        let end = kept.pieces.last().unwrap().end;
        assert!((kept.end.y - end.y).abs() < 1e-9 && (kept.end.x - end.x).abs() < 1e-9);
        assert!(!kept.closed);
        assert!(
            (kept.gap_m - (100.0 - end.y).abs()).abs() < 1e-6,
            "{}",
            kept.gap_m
        );
        // a map that holds the whole line leaves it, and nothing is reported
        let (mut whole, stretches) = bridge_lines();
        let (found, clipped) = clip_to_map(&mut whole, 1000.0, &stretches);
        assert_eq!((found.len(), clipped.len()), (0, 0));
        assert_eq!(pieces(&whole), all);
        assert!(whole[0].outcome.as_ref().unwrap().closed);
    }

    #[test]
    fn a_stretch_clipped_to_nothing_ends_where_it_starts() {
        let (mut lines, stretches) = bridge_lines();
        let start = lines[0].outcome.as_ref().unwrap().pieces[0].start;
        // the map ends before the first piece does
        let (found, _) = clip_to_map(&mut lines, -10.0, &stretches);
        assert_eq!(found.len(), 1);
        let kept = lines[0].outcome.as_ref().unwrap();
        assert_eq!(kept.pieces.len(), 0);
        assert!((kept.end.x - start.x).abs() < 1e-9 && (kept.end.y - start.y).abs() < 1e-9);
    }

    #[test]
    fn objects_beyond_the_map_edge_are_dropped_one_gap_for_each_stretch() {
        let object = |stretch: &str, slot: u32, x: f64| GeneratedObject {
            id: ObjectId {
                feature: stretch.to_string(),
                preset: "rail".to_string(),
                slot,
            },
            model: "m".to_string(),
            x,
            y: 10.0,
            yaw: 0.0,
            scale: 1.0,
        };
        let mut objects = vec![
            object("a:1-2", 0, 500.0),
            object("a:1-2", 1, 1000.5),
            object("a:1-2", 2, 1001.0),
            object("b:3-4", 0, -2.0),
            object("b:3-4", 1, 0.0),
        ];
        let found = drop_outside_the_map(&mut objects, 1000.0);
        assert_eq!(objects.len(), 2);
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(found.iter().all(|v| v.rule == Rule::RailGap));
        assert!(found[0].message.contains("a:1-2") && found[0].message.contains("2 object"));
        assert!(found[1].message.contains("b:3-4"));
        assert_eq!(drop_outside_the_map(&mut objects, 1000.0).len(), 0);
    }

    fn rail_kind(bridge: bool) -> naves_core::features::FeatureKind {
        naves_core::features::FeatureKind::Rail {
            set: naves_core::catalog::Family::Rail,
            trackbed_only: false,
            bridge,
            tunnel: false,
            service: None,
            layer: i8::from(bridge),
            tracks: 1,
        }
    }

    /// A straight of 200 m (way 1), a half circle of 10 m radius that no piece can follow (way 2, apart from it) and a
    /// bridge of 100 m (way 3).
    #[test]
    fn a_stretch_the_placement_after_a_cut_leaves_out_is_a_finding_of_its_own() {
        // the first placement laid track on stretches a and b; the second, after a bridge span was cut into a, lays the parts of
        // a but leaves b out: b is a `rail_stretch_lost` at its line, a is no finding (task 16 B3d)
        let stretch = |id: &str, points: Vec<(f64, f64)>| naves_core::roadnet::Stretch {
            points,
            family: naves_core::catalog::Family::Rail,
            ..plain_stretch(id, false)
        };
        let mut before = RailTrack::default();
        before.sets.insert("a".to_string(), false);
        before.sets.insert("b".to_string(), false);
        before.rails.stretches = vec![
            stretch("a", vec![(0.0, 0.0), (100.0, 0.0)]),
            stretch("b", vec![(100.0, 0.0), (100.0, 60.0)]),
        ];
        let mut after = RailTrack::default();
        after.sets.insert("a/after0".to_string(), false);
        after.sets.insert("a/bridge0".to_string(), false);
        after.sets.insert("a".to_string(), false);
        after.rails.stretches = vec![
            stretch("a", vec![(0.0, 0.0), (40.0, 0.0)]),
            stretch("a/bridge0", vec![(40.0, 0.0), (60.0, 0.0)]),
            stretch("a/after0", vec![(60.0, 0.0), (100.0, 0.0)]),
            stretch("b", vec![(100.0, 0.0), (100.0, 60.0)]),
        ];
        let track = carry_widening(Some(before), after);
        let lost: Vec<&Violation> = track
            .violations
            .iter()
            .filter(|v| v.rule == Rule::RailStretchLost)
            .collect();
        assert_eq!(lost.len(), 1, "{:?}", track.violations);
        assert!(
            lost[0].message.contains("stretch b "),
            "{}",
            lost[0].message
        );
        assert!(lost[0].message.contains("60 m"), "{}", lost[0].message);
        assert!(
            (lost[0].at.0 - 100.0).abs() < 1e-9 && (lost[0].at.1 - 30.0).abs() < 1e-9,
            "{:?}",
            lost[0].at
        );
    }

    #[test]
    fn a_lost_part_after_a_new_bridge_and_a_loss_in_an_earlier_placement_are_told() {
        // a keeps its first part and its bridge but loses the part after the bridge; b is lost by the first placement after a
        // cut and stays lost in the second: both are told once by the last placement (task 16 B3d, I5)
        let stretch = |id: &str, points: Vec<(f64, f64)>| naves_core::roadnet::Stretch {
            points,
            family: naves_core::catalog::Family::Rail,
            ..plain_stretch(id, false)
        };
        let mut first = RailTrack::default();
        first.sets.insert("a".to_string(), false);
        first.sets.insert("b".to_string(), false);
        first.rails.stretches = vec![
            stretch("a", vec![(0.0, 0.0), (100.0, 0.0)]),
            stretch("b", vec![(100.0, 0.0), (100.0, 60.0)]),
        ];
        // the first placement after a cut (the water): b is left out
        let mut water = RailTrack::default();
        water.sets.insert("a".to_string(), false);
        water.rails.stretches = first.rails.stretches.clone();
        let water = carry_widening(Some(first), water);
        // the second (the rail bridge spans): a is cut, its part after the bridge is left out, b still has none
        let mut spans = RailTrack::default();
        spans.sets.insert("a".to_string(), false);
        spans.sets.insert("a/bridge0".to_string(), false);
        spans.rails.stretches = vec![
            stretch("a", vec![(0.0, 0.0), (40.0, 0.0)]),
            stretch("a/bridge0", vec![(40.0, 0.0), (60.0, 0.0)]),
            stretch("a/after0", vec![(60.0, 0.0), (100.0, 0.0)]),
            stretch("b", vec![(100.0, 0.0), (100.0, 60.0)]),
        ];
        let track = carry_widening(Some(water), spans);
        let mut lost: Vec<&str> = track
            .violations
            .iter()
            .filter(|v| v.rule == Rule::RailStretchLost)
            .map(|v| v.message.as_str())
            .collect();
        lost.sort_unstable();
        assert_eq!(lost.len(), 2, "{:?}", track.violations);
        assert!(lost[0].contains("stretch a/after0 (40 m)"), "{lost:?}");
        assert!(lost[1].contains("stretch b (60 m)"), "{lost:?}");
    }

    fn straight_circle_bridge() -> (Vec<Feature>, naves_core::roadnet::Rails) {
        let circle: Vec<(f64, f64)> = (0..=30)
            .map(|i| {
                let t = std::f64::consts::PI * f64::from(i) / 30.0;
                (600.0 - 10.0 * t.cos(), 600.0 + 10.0 * t.sin())
            })
            .collect();
        let circle_way = Feature {
            id: "osm/way/2/0".to_string(),
            way_id: 2,
            source: naves_core::features::Source::Osm,
            kind: rail_kind(false),
            nodes: (0..circle.len())
                .map(|i| 2000 + i64::try_from(i).unwrap())
                .collect(),
            points: circle,
        };
        let features = vec![
            line_way(1, rail_kind(false), [(100.0, 100.0), (300.0, 100.0)]),
            circle_way,
            line_way(3, rail_kind(true), [(100.0, 800.0), (200.0, 800.0)]),
        ];
        let rails = split_rails(&build_graph(&features)).1;
        (features, rails)
    }

    #[test]
    fn a_tight_bend_is_widened_and_counted_and_the_stretch_is_not_left_out() {
        let catalog = naves_core::catalog::testing::synthetic_catalog();
        // 300 m north, a right turn of 90 degrees at 60 m radius, 300 m east
        let mut points = vec![(1000.0, 100.0), (1000.0, 250.0), (1000.0, 400.0)];
        for i in 1..=30 {
            let a = std::f64::consts::FRAC_PI_2 * f64::from(i) / 30.0;
            points.push((1060.0 - 60.0 * a.cos(), 400.0 + 60.0 * a.sin()));
        }
        points.push((1210.0, 460.0));
        points.push((1360.0, 460.0));
        let way = Feature {
            id: "osm/way/9/0".to_string(),
            way_id: 9,
            source: naves_core::features::Source::Osm,
            kind: rail_kind(false),
            nodes: (0..points.len())
                .map(|i| 9000 + i64::try_from(i).unwrap())
                .collect(),
            points,
        };
        let features = vec![way];
        let rails = split_rails(&build_graph(&features)).1;
        let track = place_rails(
            &features,
            &BTreeSet::new(),
            &rails,
            &BTreeSet::new(),
            &catalog,
            2000.0,
            &[],
            &RailRoads::none(),
            None,
        );
        assert_eq!(track.widened_curves, 1);
        assert!(track.widen_max_move_m > 1.0, "{}", track.widen_max_move_m);
        assert!(
            track
                .violations
                .iter()
                .all(|v| !v.message.contains("left out")),
            "{:?}",
            track.violations
        );
        assert_eq!(track.sets.len(), 1);
    }

    #[test]
    fn every_track_piece_that_lies_turned_round_is_marked_so_not_only_bridge_ends() {
        let catalog = naves_core::catalog::testing::synthetic_catalog();
        // north, a right turn of 90 degrees at 60 m radius (widened to the set's tightest arc), east, then a left turn
        let mut points = vec![(1000.0, 100.0), (1000.0, 250.0), (1000.0, 400.0)];
        for i in 1..=30 {
            let a = std::f64::consts::FRAC_PI_2 * f64::from(i) / 30.0;
            points.push((1060.0 - 60.0 * a.cos(), 400.0 + 60.0 * a.sin()));
        }
        points.push((1210.0, 460.0));
        points.push((1360.0, 460.0));
        for i in 1..=30 {
            let a = std::f64::consts::FRAC_PI_2 * f64::from(i) / 30.0;
            points.push((1360.0 + 150.0 * a.sin(), 610.0 - 150.0 * a.cos()));
        }
        points.push((1510.0, 760.0));
        let way = Feature {
            id: "osm/way/9/0".to_string(),
            way_id: 9,
            source: naves_core::features::Source::Osm,
            kind: rail_kind(false),
            nodes: (0..points.len())
                .map(|i| 9000 + i64::try_from(i).unwrap())
                .collect(),
            points,
        };
        let features = vec![way];
        let rails = split_rails(&build_graph(&features)).1;
        let track = place_rails(
            &features,
            &BTreeSet::new(),
            &rails,
            &BTreeSet::new(),
            &catalog,
            2000.0,
            &[],
            &RailRoads::none(),
            None,
        );
        let mut turned_round = 0;
        let mut upright = 0;
        // the travel at a piece is the way from the piece before it to the piece after it
        let objects = &track.objects;
        for k in 1..objects.len().saturating_sub(1) {
            let (before, piece, after) = (&objects[k - 1], &objects[k], &objects[k + 1]);
            let travel = (after.x - before.x, after.y - before.y);
            let against = piece.yaw.sin() * travel.0 + piece.yaw.cos() * travel.1 < 0.0;
            assert_eq!(track.turned.contains(&piece.id), against, "{:?}", piece.id);
            if against {
                turned_round += 1;
            } else {
                upright += 1;
            }
        }
        assert!(
            upright > 0 && turned_round > 0,
            "{upright} {turned_round}: the fixture needs both ({} objects, {:?})",
            track.objects.len(),
            track.violations
        );
    }

    #[test]
    fn the_track_hands_on_the_widened_rails_and_looking_again_changes_nothing() {
        let catalog = naves_core::catalog::testing::synthetic_catalog();
        let mut points = vec![(1000.0, 100.0), (1000.0, 250.0), (1000.0, 400.0)];
        for i in 1..=30 {
            let a = std::f64::consts::FRAC_PI_2 * f64::from(i) / 30.0;
            points.push((1060.0 - 60.0 * a.cos(), 400.0 + 60.0 * a.sin()));
        }
        points.push((1210.0, 460.0));
        points.push((1360.0, 460.0));
        let way = Feature {
            id: "osm/way/9/0".to_string(),
            way_id: 9,
            source: naves_core::features::Source::Osm,
            kind: rail_kind(false),
            nodes: (0..points.len())
                .map(|i| 9000 + i64::try_from(i).unwrap())
                .collect(),
            points,
        };
        let features = vec![way];
        let rails = split_rails(&build_graph(&features)).1;
        let strict = BTreeSet::new();
        let track = place_rails(
            &features,
            &BTreeSet::new(),
            &rails,
            &strict,
            &catalog,
            2000.0,
            &[],
            &RailRoads::none(),
            None,
        );
        let (osm, widened) = (&rails.stretches[0], &track.rails.stretches[0]);
        assert_ne!(osm.points, widened.points, "the rails are the widened ones");
        assert_eq!((osm.start, osm.end), (widened.start, widened.end));
        assert_eq!(osm.points.first(), widened.points.first());
        assert_eq!(osm.points.last(), widened.points.last());
        // the placed pieces lie on the widened line, which is what the signals, crossings and bridges are made from
        let near = |p: (f64, f64)| {
            widened
                .points
                .windows(2)
                .map(|w| {
                    let (a, b) = (w[0], w[1]);
                    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                    let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy)
                        / (dx * dx + dy * dy).max(1e-12))
                    .clamp(0.0, 1.0);
                    (p.0 - a.0 - t * dx).hypot(p.1 - a.1 - t * dy)
                })
                .fold(f64::INFINITY, f64::min)
        };
        let ends: Vec<(f64, f64)> = track
            .chains
            .iter()
            .flatten()
            .map(|p| (p.end.x, p.end.y))
            .collect();
        assert!(ends.len() > 3, "{ends:?}");
        assert!(
            ends.iter().all(|&p| near(p) <= 1.0),
            "pieces off the widened line"
        );
        // placing the widened rails again widens nothing and moves nothing
        let again = place_rails(
            &features,
            &BTreeSet::new(),
            &track.rails,
            &strict,
            &catalog,
            2000.0,
            &[],
            &RailRoads::none(),
            None,
        );
        assert_eq!(again.rails, track.rails);
        assert_eq!(again.widened_curves, 0);
    }

    /// A road of `road` (way 2) and a rail along y = 0 (way 1) whose line was moved to `moved`, its line of OpenStreetMap kept.
    fn road_and_moved_rail(
        road: Vec<(f64, f64)>,
        moved: &[(f64, f64)],
    ) -> (RoadGraph, naves_core::roadnet::Rails) {
        let road = Feature {
            nodes: (0..road.len())
                .map(|i| 20 + i64::try_from(i).unwrap())
                .collect(),
            points: road,
            ..way(
                2,
                naves_core::catalog::Family::Asf3,
                naves_core::features::Oneway::No,
                false,
            )
        };
        let rail = line_way(1, rail_kind(false), [(0.0, 0.0), (200.0, 0.0)]);
        let (graph, mut rails) = split_rails(&build_graph(&[road, rail]));
        for s in &mut rails.stretches {
            rails.osm_lines.insert(s.id.clone(), s.points.clone());
            s.points = moved.to_vec();
        }
        (graph, rails)
    }

    #[test]
    fn a_widened_curve_over_a_junction_beside_the_track_stays_a_conflict() {
        // the same road ending 1 m short of the track, but another road goes on from its end: a junction, no dead end. The
        // clearance counts no crossing there and nothing holds it, so the curve over it is a road_rail_conflict (B3d, I6)
        let swing = [
            (0.0, 0.0),
            (60.0, 0.0),
            (100.0, -4.0),
            (140.0, 0.0),
            (200.0, 0.0),
        ];
        let road = |id: i64, nodes: Vec<i64>, points: Vec<(f64, f64)>| Feature {
            nodes,
            points,
            ..way(
                id,
                naves_core::catalog::Family::Asf3,
                naves_core::features::Oneway::No,
                false,
            )
        };
        let rail = line_way(1, rail_kind(false), [(0.0, 0.0), (200.0, 0.0)]);
        let features = [
            road(2, vec![20, 21], vec![(100.0, -40.0), (100.0, -1.0)]),
            road(3, vec![21, 30], vec![(100.0, -1.0), (180.0, -1.0)]),
            rail,
        ];
        let (roads, mut rails) = split_rails(&build_graph(&features));
        for s in &mut rails.stretches {
            rails.osm_lines.insert(s.id.clone(), s.points.clone());
            s.points = swing.to_vec();
        }
        let found = false_crossing_violations(&roads, &rails);
        assert_ne!(found.len(), 0);
        assert!(
            found.iter().all(|v| v.rule == Rule::RoadRailConflict),
            "{found:?}"
        );
    }

    #[test]
    fn a_widened_curve_over_the_end_of_a_road_drawn_ending_at_the_track_is_a_crossing_exception() {
        // OpenStreetMap draws the road ending 1 m short of the track; the widened curve swings 4 m out and passes over its end.
        // That is the end the step holds as a contact (task 16 B3d, class C): a corridor_exception of a level crossing, not
        // a defect. A road beside the track that the curve cuts across in its middle stays a road_rail_conflict
        let swing = [
            (0.0, 0.0),
            (60.0, 0.0),
            (100.0, -4.0),
            (140.0, 0.0),
            (200.0, 0.0),
        ];
        let (roads, rails) = road_and_moved_rail(vec![(100.0, -40.0), (100.0, -1.0)], &swing);
        let found = false_crossing_violations(&roads, &rails);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].rule, Rule::CorridorException, "{found:?}");
        assert!(
            found[0].message.contains("dead end at the track"),
            "{}",
            found[0].message
        );
        let deep = [
            (0.0, 0.0),
            (60.0, 0.0),
            (100.0, -20.0),
            (140.0, 0.0),
            (200.0, 0.0),
        ];
        let (roads, rails) = road_and_moved_rail(vec![(0.0, -10.0), (200.0, -10.0)], &deep);
        let found = false_crossing_violations(&roads, &rails);
        assert_ne!(found.len(), 0);
        assert!(
            found.iter().all(|v| v.rule == Rule::RoadRailConflict),
            "{found:?}"
        );
    }

    /// The rails of a line north, a right turn of 90 degrees at 60 m radius (tighter than the set's tightest arc), and east.
    fn tight_bend_rails() -> (Vec<Feature>, naves_core::roadnet::Rails) {
        let mut points = vec![(1000.0, 100.0), (1000.0, 250.0), (1000.0, 400.0)];
        for i in 1..=30 {
            let a = std::f64::consts::FRAC_PI_2 * f64::from(i) / 30.0;
            points.push((1060.0 - 60.0 * a.cos(), 400.0 + 60.0 * a.sin()));
        }
        points.push((1210.0, 460.0));
        points.push((1360.0, 460.0));
        let way = Feature {
            id: "osm/way/9/0".to_string(),
            way_id: 9,
            source: naves_core::features::Source::Osm,
            kind: rail_kind(false),
            nodes: (0..points.len())
                .map(|i| 9000 + i64::try_from(i).unwrap())
                .collect(),
            points,
        };
        let features = vec![way];
        let rails = split_rails(&build_graph(&features)).1;
        (features, rails)
    }

    #[test]
    fn a_placement_after_a_cut_fits_the_chosen_lines_as_they_are() {
        // the lines a placement after a cut gets are the ones an earlier fit chose: widening one again moves its curve and the
        // track that continues from it, which lost a 1.1 km stretch on the map (task 16 B3d). The line the first fit widened
        // the tight bend to is placed again as it is
        let catalog = naves_core::catalog::testing::synthetic_catalog();
        let (features, rails) = tight_bend_rails();
        let first = place_rails(
            &features,
            &BTreeSet::new(),
            &rails,
            &BTreeSet::new(),
            &catalog,
            2000.0,
            &[],
            &RailRoads::none(),
            None,
        );
        assert_eq!(first.widened_curves, 1, "{:?}", first.violations);
        let again = place_rails_again(
            &features,
            &BTreeSet::new(),
            &first.rails,
            &BTreeSet::new(),
            &catalog,
            2000.0,
            &[],
            &RailRoads::none(),
        );
        assert_eq!(again.rails.stretches, first.rails.stretches);
        assert_eq!(again.widened_curves, 0);
        assert_eq!(again.sets.len(), 1, "{:?}", again.violations);
    }

    #[test]
    fn a_chosen_line_tighter_than_the_widening_floor_is_not_widened_again_after_a_cut() {
        // a gentle bend a little tighter than the floor the widening keeps to: the first fit widens it, a placement after a
        // cut that is given it as a chosen line lays it as it is (the map's 1343869452: widening it again moved the curve, the
        // bridge after it and lost the next 1.1 km; task 16 B3d, T1)
        let catalog = naves_core::catalog::testing::synthetic_catalog();
        let (radius, turn) = (108.0_f64, 15.0_f64.to_radians());
        let mut points = vec![(1000.0, 100.0), (1000.0, 250.0), (1000.0, 400.0)];
        for i in 1..=10 {
            let a = turn * f64::from(i) / 10.0;
            points.push((1000.0 + radius - radius * a.cos(), 400.0 + radius * a.sin()));
        }
        let (x, y) = *points.last().unwrap();
        points.push((x + 150.0 * turn.sin(), y + 150.0 * turn.cos()));
        let way = Feature {
            id: "osm/way/9/0".to_string(),
            way_id: 9,
            source: naves_core::features::Source::Osm,
            kind: rail_kind(false),
            nodes: (0..points.len())
                .map(|i| 9000 + i64::try_from(i).unwrap())
                .collect(),
            points,
        };
        let features = vec![way];
        let rails = split_rails(&build_graph(&features)).1;
        let place = |from_drawn: bool| {
            if from_drawn {
                place_rails(
                    &features,
                    &BTreeSet::new(),
                    &rails,
                    &BTreeSet::new(),
                    &catalog,
                    2000.0,
                    &[],
                    &RailRoads::none(),
                    None,
                )
            } else {
                place_rails_again(
                    &features,
                    &BTreeSet::new(),
                    &rails,
                    &BTreeSet::new(),
                    &catalog,
                    2000.0,
                    &[],
                    &RailRoads::none(),
                )
            }
        };
        let widened = place(true);
        assert_eq!(
            widened.widened_curves, 1,
            "the bend should be below the floor for this test"
        );
        assert_ne!(widened.rails.stretches[0].points, rails.stretches[0].points);
        let again = place(false);
        assert_eq!(again.sets.len(), 1, "{:?}", again.violations);
        assert_eq!(again.widened_curves, 0);
        assert_eq!(again.rails.stretches[0].points, rails.stretches[0].points);
    }

    #[test]
    fn a_chosen_line_that_no_longer_fits_falls_back_to_the_widenings_of_its_line_of_openstreetmap()
    {
        let catalog = naves_core::catalog::testing::synthetic_catalog();
        let (features, mut rails) = tight_bend_rails();
        // the line of OpenStreetMap the chosen line came from: the same bend, drawn with one point more
        let mut osm = rails.stretches[0].points.clone();
        let (a, b) = (osm[0], osm[1]);
        osm.insert(1, (a.0.midpoint(b.0), a.1.midpoint(b.1)));
        rails.osm_lines.insert(rails.stretches[0].id.clone(), osm);
        let again = place_rails_again(
            &features,
            &BTreeSet::new(),
            &rails,
            &BTreeSet::new(),
            &catalog,
            2000.0,
            &[],
            &RailRoads::none(),
        );
        assert_eq!(again.sets.len(), 1, "{:?}", again.violations);
        assert_eq!(again.widened_curves, 1);
        assert_ne!(again.rails.stretches[0].points, rails.stretches[0].points);
    }

    #[test]
    fn a_cut_part_and_a_stretch_on_its_drawn_line_fall_back_to_the_widenings_of_their_own_line() {
        // the tight bend does not fit as it is. A part after a bridge span (its line of OpenStreetMap is the whole stretch it
        // was cut from, whose ends are not its own) and a stretch the first fit laid on its drawn line both fall back to the
        // widenings of the line they have: the track is laid, a curve widened (task 16 B3d, I4)
        let catalog = naves_core::catalog::testing::synthetic_catalog();
        let place = |rails: &naves_core::roadnet::Rails, features: &[Feature]| {
            place_rails_again(
                features,
                &BTreeSet::new(),
                rails,
                &BTreeSet::new(),
                &catalog,
                2000.0,
                &[],
                &RailRoads::none(),
            )
        };
        let (features, mut part) = tight_bend_rails();
        let parent = part.stretches[0].id.clone();
        let mut whole = part.stretches[0].points.clone();
        whole.insert(0, (1000.0, 0.0));
        part.stretches[0].id = format!("{parent}/after0");
        part.osm_lines.clear();
        part.osm_lines.insert(part.stretches[0].id.clone(), whole);
        let again = place(&part, &features);
        assert_eq!(again.sets.len(), 1, "the part: {:?}", again.violations);
        assert_eq!(again.widened_curves, 1);
        let (features, mut drawn) = tight_bend_rails();
        drawn.osm_lines.clear();
        let line = drawn.stretches[0].points.clone();
        drawn.osm_lines.insert(drawn.stretches[0].id.clone(), line);
        let again = place(&drawn, &features);
        assert_eq!(
            again.sets.len(),
            1,
            "on its drawn line: {:?}",
            again.violations
        );
    }

    #[test]
    fn the_measures_count_only_stretches_that_carry_pieces() {
        let catalog = naves_core::catalog::testing::synthetic_catalog();
        let (features, rails) = straight_circle_bridge();
        let track = place_rails(
            &features,
            &BTreeSet::new(),
            &rails,
            &BTreeSet::new(),
            &catalog,
            1000.0,
            &[],
            &RailRoads::none(),
            None,
        );
        // the circle is left out: it is a finding and not in the lengths, the sets or the pieces
        assert!(
            track
                .violations
                .iter()
                .any(|v| v.message.contains("2:") && v.message.contains("left out")),
            "{:?}",
            track.violations
        );
        assert_eq!(track.sets.len(), 2, "{:?}", track.sets);
        assert!(track.sets.keys().all(|k| !k.starts_with("2:")));
        assert!((track.track_m - 300.0).abs() < 1e-6, "{}", track.track_m);
        assert_eq!(track.bridge_count, 1);
        assert!(track.piece_count >= 6, "{}", track.piece_count);
        // a map that holds none of them clips every stretch to nothing: nothing is counted
        let none = place_rails(
            &features,
            &BTreeSet::new(),
            &rails,
            &BTreeSet::new(),
            &catalog,
            50.0,
            &[],
            &RailRoads::none(),
            None,
        );
        assert_eq!(none.sets.len(), 0, "{:?}", none.sets);
        assert_eq!((none.piece_count, none.bridge_count), (0, 0));
        assert!(none.track_m.abs() < 1e-9, "{}", none.track_m);
        assert_eq!(none.chains.iter().map(Vec::len).sum::<usize>(), 0);
    }

    #[test]
    fn a_trackbed_gets_no_signal_and_a_standard_spur_on_the_small_set_a_small_line_break() {
        let catalog = naves_core::catalog::testing::synthetic_catalog();
        let node = |kind: &str, at: (f64, f64)| naves_core::railgraph::RailNode {
            id: 99,
            point: at,
            tags: BTreeMap::from([("railway".to_string(), kind.to_string())]),
        };
        let strip = || strip_at(vec![0], vec![(500.0, 600.0, 120.0), (700.0, 600.0, 120.0)]);
        let made = |trackbed: bool, small: Option<bool>, kind: &str, at: (f64, f64)| {
            let (graph, rails, _) = road_over_a_rail();
            let joined = join_rails(&graph, &rails);
            let rail = rails.stretches[0].id.clone();
            let mut track = RailTrack {
                chains: vec![vec![rail_piece(&rail)]],
                beds: vec![RailBed {
                    stretch: rail.clone(),
                    points: rails.stretches[0].points.clone(),
                    width_m: RAIL_BED_SINGLE_M,
                    shaped: true,
                    trackbed,
                }],
                ..RailTrack::default()
            };
            if let Some(small) = small {
                track.sets.insert(rail, small);
            }
            track.set_points(&joined, &[node(kind, at)], &[], &[]);
            track.set_crossings(&joined, &[], &catalog, None);
            track.solved(vec![strip()]);
            track
        };
        // a signal on track stands; on an abandoned line it does not
        assert_eq!(made(false, None, "signal", (550.0, 600.0)).objects.len(), 1);
        assert_eq!(made(true, None, "signal", (550.0, 600.0)).objects.len(), 0);
        assert_eq!(
            made(true, None, "buffer_stop", (700.0, 600.0))
                .objects
                .len(),
            0
        );
        // the line break follows the set the track was placed with
        let model = |small| {
            made(false, small, "buffer_stop", (700.0, 600.0)).objects[0]
                .model
                .clone()
        };
        assert_eq!(model(None), naves_core::rail::LINE_BREAK_MODEL);
        assert_eq!(model(Some(false)), naves_core::rail::LINE_BREAK_MODEL);
        assert_eq!(model(Some(true)), naves_core::rail::LINE_BREAK_SMALL_MODEL);
    }

    #[test]
    fn the_platforms_that_were_made_are_counted() {
        let catalog = naves_core::catalog::testing::synthetic_catalog();
        let (graph, rails, _) = road_over_a_rail();
        let joined = join_rails(&graph, &rails);
        let rail = rails.stretches[0].id.clone();
        let mut track = RailTrack {
            chains: vec![vec![rail_piece(&rail)]],
            ..RailTrack::default()
        };
        let station = naves_core::railgraph::RailNode {
            id: 98,
            point: (600.0, 600.0),
            tags: BTreeMap::from([("railway".to_string(), "station".to_string())]),
        };
        track.set_points(&joined, &[station], &[], &[]);
        track.set_crossings(&joined, &[], &catalog, None);
        track.solved(vec![strip_at(
            vec![0],
            vec![(500.0, 600.0, 120.0), (700.0, 600.0, 120.0)],
        )]);
        // a station gets a platform on each side
        assert_eq!(track.platforms_made, 2);
        assert_eq!(track.report(&[], &level_ground()).platforms, 2);
    }

    #[test]
    fn a_way_that_is_cut_at_the_map_edge_is_read_in_its_first_part() {
        let (graph, rails, _) = road_over_a_rail();
        let joined = join_rails(&graph, &rails);
        let stretch = joined
            .stretches
            .iter()
            .find(|s| s.id.starts_with("1:"))
            .unwrap();
        let part = |n: u32, points: Vec<(f64, f64)>| Feature {
            id: format!("osm/way/1/{n}"),
            points,
            ..line_way(1, rail_kind(false), [(0.0, 0.0), (0.0, 1.0)])
        };
        // the first part runs against the stretch; a later part of the way lies beyond the stretch's end
        let (first, last) = (
            *stretch.points.first().unwrap(),
            *stretch.points.last().unwrap(),
        );
        let features = vec![
            part(0, vec![last, first]),
            part(1, vec![(last.0 + 500.0, last.1), (last.0 + 600.0, last.1)]),
        ];
        assert!(runs_against_its_way(stretch, &features));
        let features = vec![
            part(0, vec![first, last]),
            part(
                1,
                vec![(first.0 - 500.0, first.1), (first.0 - 600.0, first.1)],
            ),
        ];
        assert!(!runs_against_its_way(stretch, &features));
    }

    /// One cell of 8 m whose south-east and north-west corners are 10 m up: in its middle the two triangles of the
    /// game lie 10 m high, the bilinear patch 5 m.
    fn saddle() -> Heightmap {
        Heightmap {
            size: 2,
            cell_m: 8.0,
            h: vec![0.0, 10.0, 10.0, 0.0],
        }
    }

    fn placed_model(model: &str) -> PlacedModel {
        PlacedModel {
            id: 1,
            model: model.to_owned(),
            at: (0.0, 0.0),
            yaw_deg: 0.0,
            scale: 1.0,
            pitch_deg: 0.0,
            roll_deg: 0.0,
            height: naves_core::edits::HeightMode::Offset(2.0),
            earthwork: None,
            by: naves_core::edits::By::User,
        }
    }

    #[test]
    fn a_model_placed_by_hand_stands_on_the_ground_the_game_draws() {
        let entry = placed_model("dz\\rocks\\a.p3d");
        let resolved = ResolvedEdits {
            models: vec![(1, &entry, (4.0, 4.0))],
            bridges: Vec::new(),
            models_outside: Vec::new(),
            bridges_outside: Vec::new(),
            broken: Vec::new(),
        };
        let placed = apply_object_edits(&mut Vec::new(), resolved, &saddle(), 0.5, None);
        // 10 m of ground and the offset of 2 m at half the height scale
        assert_eq!(placed.heights, vec![11.0]);
    }

    #[test]
    fn the_pad_of_a_part_placed_by_hand_is_at_the_ground_the_game_draws() {
        let catalog = naves_core::catalog::testing::synthetic_catalog();
        let piece = naves_core::catalog::testing::synthetic_models()
            .into_keys()
            .find(|path| path.contains("\\roads\\parts\\asf"))
            .unwrap();
        let entry = placed_model(&piece);
        let project = Project::new("Test", 47.55, 12.975, 1500.0);
        let frame = MapGeo::new(&project).unwrap();
        let (fits, _) = fit_shapes(
            &[(1, &entry, (4.0, 4.0))],
            &[],
            Some(&catalog),
            &frame,
            &saddle(),
            &project.scale,
        );
        let target = fits.shapes.first().and_then(|shape| shape.target);
        assert_eq!(
            target,
            Some(naves_core::edits::Height::Level(
                10.0 / project.scale.height
            ))
        );
    }

    #[test]
    fn a_pole_model_of_the_user_stands_on_the_ground_the_game_draws() {
        let pole = Pole {
            id: ObjectId {
                preset: POWER_PRESET.to_owned(),
                feature: "way:1".to_owned(),
                slot: 0,
            },
            at: (4.0, 4.0),
            yaw: 0.0,
            model: "dz\\rocks\\a.p3d".to_owned(),
            class: naves_core::power::LineClass::Minor,
            foot_m: 0.0,
            added: false,
            moved: false,
            joint: false,
        };
        assert_eq!(pole_height(&pole, &saddle()), 10.0);
    }
}
