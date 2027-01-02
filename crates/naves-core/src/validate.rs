// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The violations of the road build: what the generation could not do, or did and cannot vouch for.
//!
//! Each rule has a stable id (for the report and for MCP filters) and a message that says what is wrong and
//! where, in the words the editor shows.

use std::collections::{BTreeMap, BTreeSet};

use crate::bridgekind::{BridgeKind, Fallback};
use crate::checks::{DriveState, PieceCheck, SteepPathSection};
use crate::conform::{Buried, Conformed, Holder, POST_FLOATS_M, PostFloat};
use crate::crosses::CROSS_PRESET;
use crate::culvert::PlacedPipe;
use crate::dips::{Dip, DipAction};
use crate::edits::{EditIssue, EditReport, ElementId, TerrainIssue, TerrainReport};
use crate::forestry::FOREST_PRESET;
use crate::heightmap::{Heightmap, MapGeo};
use crate::junctions::{HOLD_M, Junction, JunctionKind, Junctions};
use crate::limits::{CROSS_FALL_LIMIT, RAMP_JOINT_MIN_M, earthwork_allowance_m};
use crate::lot::{LOT_MAX_MOVE_M, LOT_STEEP, LotReport, Outcome, centre, segment_distance};
use crate::netclean::{ApproachKind, CleanReport};
use crate::objects::{OrphanedEdit, PlacedObject};
use crate::osm::LandPolygon;
use crate::overlay_end::CapShape;
use crate::power::POWER_PRESET;
use crate::profile::{CLEARANCE_TOLERANCE_M, GradeExcess, GradeExcessKind, Profiles};
use crate::project::Scale;
use crate::reroute::{RerouteReport, ZoneOutcome};
use crate::roadnet::{
    DroppedDuplicate, Levelled, Stretch, T_ARM_MAX_DEG, T_ARM_MIN_DEG, T_THROUGH_BEND_MAX_DEG,
};
use crate::roadplace::{
    JunctionRefused, OVERLAY_DROP_M, PlacedKind, PlacedNetwork, RailLine, Underpass,
};
use crate::rocks::ROCK_PRESET;
use crate::smooth::SmoothReport;
use crate::surface::SurfaceClass;
use crate::surround::{ExclusionMask, KeepKind};
use crate::vegetation::VegetationReport;
use crate::vegetation::bands::{
    Band, DWARF_PINE_SPECIES, Wander, belt_may_hold_at, effective_height_m, tree_may_grow_at,
};
use crate::vegetation::tags::{Kind, TreeTags};
use crate::water::crossings::CrossingKind;
use crate::water::pipes::{Left, PipeRow, Unlaid};

/// A bridge's deck that ends this far (metres) above or below the road or junction it joins is a finding.
pub const END_STEP_TOL_M: f64 = 0.5;
/// How far beyond a junction's patch a junction of a bridge's roads may lie from the end of its deck, inside a
/// chain, for the strip that runs through the patch to be compared with the junction's plane: the run from the
/// deck to the next variable of the height solve is at most a piece (25 m) long. The 25 m is set by hand from the
/// longest piece of the catalog, not derived from it: a longer piece would put its junction out of reach and its break
/// would not be compared.
pub const CROSSING_REACH_M: f64 = 25.0;
/// A chain end this close (metres) to the end of a deck is where the deck ends.
const END_JOIN_M: f64 = 1.5;
/// The priority of water among the OSM areas.
pub const WATER_PRIORITY: u8 = 3;
/// Places where the earthworks are capped are reported once per square of this many metres.
const REGION_M: f64 = 50.0;

/// What a violation is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Rule {
    /// A road or drivable track that vehicles cannot drive.
    RoadNotDrivable,
    /// A road piece in the air or buried.
    RoadMissesTerrain,
    /// A path that is too steep to walk.
    PathTooSteep,
    /// A profile that exceeds the grade limits of its road.
    RoadGrade,
    /// A road that does not meet what it has to meet.
    RoadGap,
    /// A road that meets the end of a bridge turned away from the deck's heading.
    RoadKink,
    /// A road piece standing in water.
    RoadInWater,
    /// Two roads that want different heights at one place.
    RoadConflict,
    /// Earthworks that stop at the cap and leave a step.
    EarthworksCapped,
    /// A bank between two terrain vertices beside roads is steeper than the cut or fill slope allows (the grid
    /// height solve could not keep it).
    BankTooSteep,
    /// An edit that outlived its object.
    OrphanedEdit,
    /// Roads that all end at one point without a junction piece (where one road runs through, the lower
    /// roads end under it instead, see `roadplace::Overlay`).
    JoinWithoutJunction,
    /// A junction piece that the placement refused because the roads do not meet it the way it is built: the
    /// side arm leaves the through road's axis outside [`crate::roadnet::T_ARM_MIN_DEG`] to
    /// [`crate::roadnet::T_ARM_MAX_DEG`] degrees, or the through road bends by
    /// [`crate::roadnet::T_THROUGH_BEND_MAX_DEG`] degrees or more at the crossing. The roads are overlaid
    /// instead (see `roadplace::JunctionRefused`).
    JunctionAngleOverlaid,
    /// The end of a road under another one that no depth hides wholly: a corner of it shows beside the other road
    /// (see `roadplace::EndShowing`).
    OverlayEndShows,
    /// The end of a road at an overlay that is not [`OVERLAY_DROP_M`] under the road that runs on there where it
    /// leaves the top road's band: its last metres rise through the road above (see the height solve).
    OverlayEndAbove,
    /// A tunnel that got no pieces.
    TunnelOmitted,
    /// A short tunnel that a bridge crosses, built as a plain road below it (information).
    TunnelMadeUnderpass,
    /// A bridge that stood less than [`crate::bridgekind::LEVEL_MAX_M`] above a road it crossed, built as plain road
    /// with the two roads meeting in a level crossing (information).
    BridgeLevelled,
    /// A bridge that stood less than [`crate::bridgekind::CULVERT_MAX_M`] above a small stream, built
    /// as plain road on a fill with culvert pipes under it (information).
    BridgeCulverted,
    /// A ramp (`highway=*_link`) between the two roads of a level crossing, dropped because the two meet level there
    /// (information).
    RampDropped,
    /// Two junctions too close together for the difference of their heights.
    JunctionTooSteep,
    /// A road planned further from the original ground than fits its terrain.
    RoadFarFromGround,
    /// A road standing high over water that got no bridge.
    RoadOverWater,
    /// A road that OpenStreetMap draws twice: the lower-ranked copy's overlapping part is not placed.
    RoadDuplicateDropped,
    /// A bridge over a road that does not clear it by [`crate::profile::BRIDGE_CLEARANCE_M`].
    BridgeClearance,
    /// A solid part of a bridge, or the end of its deck, on the road below it: the road does not pass through the
    /// opening. The message has the metres of the road's interval that are missing.
    BridgeBlocksRoad,
    /// An OpenStreetMap bridge laid as plain road because the install has no part for it: no concrete panels and
    /// no bridge model that fits (a bridge of at most [`crate::bridgekind::FILL_MAX_M`] is filled on purpose and
    /// is none).
    BridgeNotBuilt,
    /// Ground above the underside of a bridge's deck after the shaping: another road's core stopped the cut.
    BridgeBuried,
    /// Posts, piers or walls of a bridge that stand more than [`crate::conform::POST_FLOATS_M`] above the ground.
    BridgePostFloats,
    /// The end of a bridge's deck and the road or junction it joins differ in height by more than
    /// [`END_STEP_TOL_M`]: the deck is level and the roads on its two sides want different heights.
    BridgeEndStep,
    /// A roundabout too small to be built (a radius below [`crate::roadnet::ROUNDABOUT_KEEP_M`] or the tightest
    /// arc of its surface) that became a plain junction.
    RoadRoundaboutCollapsed,
    /// A turning loop of an ordinary road (a road that returns to its own node) too small to be built, on the same
    /// terms as [`Rule::RoadRoundaboutCollapsed`]: the loop is left out and the road ends at its centre.
    RoadLoopCollapsed,
    /// A part of a road that runs beside a road of higher rank, and was not placed (the clean-up of the graph).
    RoadSidepathDropped,
    /// A short dead end that was not placed (the clean-up of the graph).
    RoadStubDropped,
    /// The roads around a traffic island that became one junction (the clean-up of the graph).
    RoadIslandCollapsed,
    /// A traffic island that was left as it is, with the reason (the clean-up of the graph).
    RoadIslandKept,
    /// A short loop that leaves a road and comes back to it and was not placed (the clean-up of the graph).
    RoadBypassDropped,
    /// A loop back to the same road that was left as it is, with the reason (the clean-up of the graph).
    RoadBypassKept,
    /// The two carriageways of a divided road that became one road (the clean-up of the graph).
    RoadCarriagewaysMerged,
    /// Two carriageways that disturb each other and were left as they are, with the reason (the clean-up of the
    /// graph).
    RoadCarriagewaysKept,
    /// A side road whose end was bent to meet a through road square (the clean-up of the graph).
    RoadJoinSquared,
    /// A side road at a flat angle that was left as it is, with the reason (the clean-up of the graph).
    RoadJoinNotSquared,
    /// Junctions so close together that they became one (the clean-up of the graph).
    RoadJunctionsMerged,
    /// Close junctions that were left as they are, with the reason (the clean-up of the graph).
    RoadJunctionsNotMerged,
    /// A junction that was moved off the end of a bridge, so that the bridge's end touches only the road that
    /// goes on.
    BridgeApproachMade,
    /// A junction on the end of a bridge that could not be moved off it: the bridge is too short, a road passes
    /// below, or there is no room.
    BridgeEndAtJunction,
    /// A curve tighter than the road pieces can build that was widened outward (the smoothing of the graph).
    RoadCurveWidened,
    /// A curve that cannot be built as a curve: widening did not reach the radius of the road pieces.
    RoadCurveTooTight,
    /// A curve tighter than the road pieces that road planning re-routed (information).
    RoadCurvePlanned,
    /// A curve tighter than the road pieces that road planning left as drawn (warning).
    RoadCurveNotPlanned,
    /// A lot whose ground is shaped to a smooth surface (the form, the largest move and the surface class).
    LotSmoothed,
    /// A lot that gets a surface but whose ground is not shaped, with the reason.
    LotSurfaceOnly,
    /// A lot that is left alone, with the reason.
    LotExcluded,
    /// A lot whose slope is above what a vehicle can take across a road.
    LotSteep,
    /// A lot whose surface would move the ground too far, so the change is scaled for the whole lot.
    LotMoveLimited,
    /// A road inside a lot that is not built, and an access road cut at a lot's edge.
    RoadInLotDropped,
    /// An edited way that uses a node with no position; the way is left out of the build.
    EditBroken,
    /// An edit whose OSM original changed or is gone since the edit was made; the edit is applied anyway.
    EditOriginalChanged,
    /// An edited or added way none of whose nodes lies on the map.
    EditOutsideMap,
    /// An OSM extract listed in `[sources] osm` is not the file the project's copy was imported from (information).
    OsmSourceChanged,
    /// The extracts listed in `[sources] osm` are not the ones the project's copy was imported from (information).
    OsmSourcesChanged,
    /// A railway stretch that no track set can follow: it is left out and has no track pieces (warning).
    RailGap,
    /// A railway steeper than its limit (`[rail] max_grade`) where the ground does not let the profile keep it
    /// (warning).
    RailGrade,
    /// A railway whose grade changes by more than 0.5 % between two neighbouring pieces where the ground does not let
    /// the profile keep it (warning).
    RailGradeChange,
    /// A road that is not drivable (or misses the terrain, or clashes with another) where a railway's bed or slopes
    /// claimed the ground: the rail keeps its profile and the road gives way (warning). The message names both
    /// stretches. Reported in addition to the road's own finding.
    RoadRailConflict,
    /// A cut or fill at a railway's bed higher than [`crate::rail::RAIL_EARTHWORK_REPORT_M`], once for each run on a
    /// stretch (warning): the profile keeps its limits and the ground is shaped to it.
    RailEarthworkLarge,
    /// A bridge of a road over a rail that clears the rail by less than [`crate::rail::RAIL_CLEARANCE_M`], or of a rail
    /// over a road by less than [`crate::profile::BRIDGE_CLEARANCE_M`] (warning): a grade separation whose clearance cannot
    /// be met. The message gives what was reached.
    RailClearance,
    /// A road and a railway that cross level but stand more than [`crate::rail::LEVEL_STEP_TOLERANCE_M`] apart after the
    /// height solve (warning): the tie could not be kept (the rail's grade limits or a held junction), so there is a step
    /// in the road, and no crossing block is laid. The message gives both heights.
    RailLevelCrossingStep,
    /// An abandoned railway that is a bridge in OpenStreetMap: no bridge is built, and its trackbed (profile, bed, path)
    /// ends at the gap on both sides (warning). Once for each gap. Also an active railway whose bridge curves too
    /// tightly for the bridge models: no bridge and no track over the gap.
    RailBridgeNotBuilt,
    /// A railway whose track changes heading by more than [`RAIL_KINK_DEG`] where two pieces or two stretches meet and
    /// the fit could not join them pose to pose (a stretch that starts again on its own line): a kink in the
    /// track (warning). The message gives the heading change. A switch with no turnout is no kink.
    RailKink,
    /// A railway (track or trackbed) on ground that lies in water, with no bridge over it (warning). Once for each run
    /// along a stretch.
    RailInWater,
    /// An abandoned railway that left a river beside it no room for its bed (info): the trackbed is interrupted there and
    /// the river has its bed. Once for each run along a stretch.
    TrackbedGivesWay,
    /// A railway that is a tunnel in OpenStreetMap: no tunnel is built, so the line is left out there (warning). Once for
    /// each run of tunnel stretches, naming them.
    RailTunnelOmitted,
    /// A railway switch (three stretches that meet) that got no turnout (warning): the branch angle is not the turnout's, a
    /// stretch is shorter than the turnout, the stretches after it cannot be fitted from the turnout's ports or the set has no
    /// turnout of that hand. The three stretches stay plain track and join pose to pose where they can. The message says why.
    RailSwitchPlain,
    /// A signal, buffer stop, station or halt of OpenStreetMap on a railway line that was moved away from a road or widened in a
    /// curve further than [`crate::railgraph::MOVED_REACH_M`] from it: no object is made for it (warning). The message gives
    /// how far the moved line lies.
    RailPointLost,
    /// A railway stretch that carried track in the build's fit of the railway is left out when the track is fitted again after
    /// bridge spans were cut into the lines (warning): the second fit lost what the first had laid. The `rail_gap` at the
    /// stretch says why the fit failed; this one says that track was there before. The message names the stretch and how long
    /// it is.
    RailStretchLost,
    /// A piece of track whose rails would stand on the surface of a road outside a level crossing (a road along or over the
    /// track where the line could not be moved away, R63): the piece is not made (warning). Once for each run of such pieces
    /// of a railway stretch and a road.
    RailPieceOnRoad,
    /// A minor road was cut out beside a railway or a channel (the corridor step, spec 5.5): the stretch, where its run
    /// begins and ends and how long it was (information).
    CorridorRoadDropped,
    /// A road or railway the corridor step moved still stands in a water area drawn as an area after the step held the part of
    /// it that would go in (warning): the member and the place.
    CorridorInWater,
    /// A road or railway the corridor step moved whose line is still tied into a knot that its drawn line does not have after
    /// the step held the part around it (warning): no piece follows a knot, so the placement may run the road off its line.
    /// The member, the place and how far the line turns there.
    CorridorKnot,
    /// The profile of a road stretch the corridor step moved lies more than
    /// [`crate::corridor::EARTHWORK_REPORT_M`] from the original ground (warning): the cut or fill a move costs.
    CorridorEarthworkLarge,
    /// A run that still lacks its room whose cause the corridor step knows (spec 5.5): the two members, the place, the
    /// length, the shortfall, the cause in words, the id of what holds it and what to do (warning).
    CorridorException,
    /// A road lacks its room to a channel for no cause the corridor step can name (water stage on, warning): the road, the
    /// reach, the shortfall and the length.
    RoadWaterConflict,
    /// A railway lacks its room to a channel for no cause the corridor step can name (water stage on, warning).
    RailWaterConflict,
    /// An end of a bridge's deck stands higher above the original ground than the bridge can stand there (warning): more
    /// than the road's earthwork allowance, or for a panel grid more than what hangs below it plus
    /// [`crate::bridgekind::FILL_MAX_M`] and the clearance over a road or line under it (see
    /// [`crate::bridgeground::decks_far_from_ground`]). The bridge, the place, the height and the limit.
    BridgeDeckFarFromGround,
    /// A bridge that a car takes in OpenStreetMap is only painted on the ground here, because its way is a driveway or
    /// parking aisle that joins no two roads, or a hiking trail (information, see [`crate::features::painted_bridges`]). The way and the middle of it.
    BridgePainted,
    /// A bridge clears the road or line below it by more than it should plus the smallest earthwork allowance
    /// ([`crate::profile::Clearance::plausible_max_m`], warning): no road lies that far under a real deck. The place, the
    /// clearance and the limit.
    BridgeClearanceImplausible,
    /// A model in the vegetation tag file that the installed game does not have (or whose size cannot be read);
    /// the entry is left out.
    VegetationModelMissing,
    /// A tree, bush or dead-wood model of the installed game that the vegetation tag file does not tag (information);
    /// it is never chosen.
    VegetationModelUntagged,
    /// A plant that stands inside the outline of a road or a path: the exclusion mask failed.
    TreeOnRoad,
    /// A plant that stands inside a water bank: the exclusion mask failed.
    TreeInWater,
    /// A plant that stands inside a rail bed: the exclusion mask failed.
    TreeOnRail,
    /// A plant that stands inside a building, lot, bridge deck or placed model: the exclusion mask failed.
    TreeInBuilding,
    /// A plant at a height where the altitude bands let nothing grow.
    TreeAboveTreeLine,
    /// Hedges, rows and single trees that lost a part or all of themselves for want of a free place beside the road
    /// as built (information; one per build).
    VegetationFollowersDropped,
    /// A waterway drawn against the terrain: it rises along its whole length, so it is read the other way (spec 5.4).
    WaterwayReversed,
    /// A waterway in a tunnel: no water of it is at the surface, so it is left out (spec 5.4).
    WaterwayTunnelOmitted,
    /// A loop of the water that leads back into itself: it is cut at the reach that fights the terrain most, so that
    /// the water has a direction the level solve can follow (spec 5.4).
    WaterwayLoopCut,
    /// The water of a reach stands above its own ground by more than [`crate::water::levels::BACKWATER_REPORT_M`]: the
    /// lake it flows into backs it up over ground that lies below the lake's level, and that is one of the two places the
    /// water may stand higher than the terrain under it. Also a reach the terrain model has no height along, which is
    /// carried flat at the level it starts at. The message names the reach, the metres and where.
    WaterwayUphill,
    /// A lake whose bed cannot reach the depth a player swims in: its shore runs 1:5 for its first 5 m — which drop 1 m
    /// — and then 1:2 down to the bed, so a lake with no place 9 m inside its outline (a 3 m bed) has water at its
    /// deepest that a player wades through instead of swimming (spec 5.5, water plan Task 5). The message names the
    /// lake, the depth its water reaches and the depth of the bed its setting asks for.
    LakeTooShallow,
    /// A lake that gets no water and no bed: the ground around it is too low for its water to end in it, or it is so small
    /// that the terrain's grid would make a square hole of it. The message names the lake, its size and which of the two.
    LakeLeftOut,
    /// A reach of water wider than the rows of pieces its own banks hold: the water cannot be covered without a row
    /// reaching over the crest of its channel, or without a piece wider than its class's largest scale (spec 5.5, water
    /// plan Task 6, ruling 4 of the second round). The message names the reach, the width the water needs and the width
    /// the rows cover.
    RiverWiderThanPieces,
    /// Water where it should not be seen: the water of a reach standing over the ground outside its banks along a run
    /// of the reach, or the ground inside a lake's plane and outside its outline lying under the surface (spec 5.5,
    /// water plan Task 6). The message names the water, how far it stands over and how long the run is.
    WaterLeak,
    /// The water of a reach steps down at a joint of its pieces, or where it flows into other water, by more than
    /// [`crate::water::pieces::STEP_JOINT_M`]. One finding a reach, with how many joints and the highest step.
    WaterStep,
    /// A corner of the water of a reach stands over the ground by more than [`crate::water::pieces::CORNER_OVER_M`] with no
    /// other water over it. One finding a reach, with how many corners and the worst.
    WaterCorner,
    /// The underside of a bridge's deck less than [`crate::water::WATER_CLEARANCE_M`] over the water under it (spec 5.6,
    /// water plan Task 7). The message names the bridge and what is left.
    WaterClearance,
    /// Water beside a road that stands higher than it with nothing in between ([`crate::water::beside::high_runs`]). The
    /// message names the road, the water, how high and over how many metres.
    WaterAboveRoad,
    /// The carriageway at the end of a bridge has neither the deck nor ground under it ([`crate::bridge_ends`]). The message
    /// names the bridge, how much of the road is open and how deep.
    BridgeEndHole,
    /// The ground closes a river ([`crate::water::openings::closed_rivers`]): no water is seen over a stretch of it. The message
    /// names the river, how long the stretch is and whether a pipe at the mouth of a river or stream lies near it, on one side at
    /// least.
    RiverClosed,
    /// A road or a railway lies too low over the water it crosses for a pipe under it ([`crate::water::passages::closed`]).
    /// The message names both, how much height is missing and what is in the way.
    WaterCrossingClosed,
    /// A power line that is not built through at a place: a pole found no place, or an edit took one (warning).
    PowerLineInterrupted,
    /// A span of a power line that gets no wires (warning).
    PowerSpanWithoutWires,
    /// Wires that an edit left too low or too long, or that pass over a model the user placed (warning).
    PowerWireLow,
    /// Wires that pass through a tower they do not end at (warning).
    PowerWireThroughTower,
    /// A hunting stand or feeding place of OpenStreetMap that has no free place near where it is mapped (warning).
    ForestObjectLeftOut,
    /// A landmark, or a building the user wants back, that was dropped for want of room, of ground or of a model
    /// ([`crate::buildings::findings`], warning).
    LandmarkDropped,
    /// A building of which no entrance has free ground in front of it (warning).
    BuildingNoFreeEntrance,
    /// A building whose ground was moved nearly as much as a house or a landmark may be moved (warning).
    BuildingPadAtLimit,
    /// A category of building that no model of the install has, which is why buildings of it were dropped; one finding
    /// per category (warning).
    BuildingCategoryWithoutModel,
    /// An edit names a model that is in no archive, for a building that is on the map: it is chosen anew (warning).
    BuildingModelMissing,
    /// A building the user put stands with a step at its door or with its foundation in the air, where the user put it
    /// (warning).
    BuildingStep,
    /// A building that stands wrong where the user did not put it: a bug of Náves (warning).
    BuildingCheck,
}

impl Rule {
    /// Every rule, in the order violations are sorted.
    pub const ALL: [Rule; 122] = [
        Rule::RoadNotDrivable,
        Rule::RoadMissesTerrain,
        Rule::PathTooSteep,
        Rule::RoadGrade,
        Rule::RoadGap,
        Rule::RoadKink,
        Rule::RoadInWater,
        Rule::RoadConflict,
        Rule::EarthworksCapped,
        Rule::BankTooSteep,
        Rule::OrphanedEdit,
        Rule::JoinWithoutJunction,
        Rule::JunctionAngleOverlaid,
        Rule::OverlayEndShows,
        Rule::OverlayEndAbove,
        Rule::TunnelOmitted,
        Rule::TunnelMadeUnderpass,
        Rule::BridgeLevelled,
        Rule::BridgeCulverted,
        Rule::RampDropped,
        Rule::JunctionTooSteep,
        Rule::RoadFarFromGround,
        Rule::RoadOverWater,
        Rule::RoadDuplicateDropped,
        Rule::BridgeClearance,
        Rule::BridgeBlocksRoad,
        Rule::BridgeNotBuilt,
        Rule::BridgeBuried,
        Rule::BridgePostFloats,
        Rule::BridgeEndStep,
        Rule::RoadRoundaboutCollapsed,
        Rule::RoadLoopCollapsed,
        Rule::RoadSidepathDropped,
        Rule::RoadStubDropped,
        Rule::RoadIslandCollapsed,
        Rule::RoadIslandKept,
        Rule::RoadBypassDropped,
        Rule::RoadBypassKept,
        Rule::RoadCarriagewaysMerged,
        Rule::RoadCarriagewaysKept,
        Rule::RoadJoinSquared,
        Rule::RoadJoinNotSquared,
        Rule::RoadJunctionsMerged,
        Rule::RoadJunctionsNotMerged,
        Rule::BridgeApproachMade,
        Rule::BridgeEndAtJunction,
        Rule::RoadCurveWidened,
        Rule::RoadCurveTooTight,
        Rule::RoadCurvePlanned,
        Rule::RoadCurveNotPlanned,
        Rule::LotSmoothed,
        Rule::LotSurfaceOnly,
        Rule::LotExcluded,
        Rule::LotSteep,
        Rule::LotMoveLimited,
        Rule::RoadInLotDropped,
        Rule::EditBroken,
        Rule::EditOriginalChanged,
        Rule::EditOutsideMap,
        Rule::OsmSourceChanged,
        Rule::OsmSourcesChanged,
        Rule::RailGap,
        Rule::RailGrade,
        Rule::RailGradeChange,
        Rule::RoadRailConflict,
        Rule::RailEarthworkLarge,
        Rule::RailClearance,
        Rule::RailLevelCrossingStep,
        Rule::RailBridgeNotBuilt,
        Rule::RailKink,
        Rule::RailInWater,
        Rule::TrackbedGivesWay,
        Rule::RailTunnelOmitted,
        Rule::RailSwitchPlain,
        Rule::RailPointLost,
        Rule::RailStretchLost,
        Rule::RailPieceOnRoad,
        Rule::CorridorRoadDropped,
        Rule::CorridorInWater,
        Rule::CorridorKnot,
        Rule::CorridorEarthworkLarge,
        Rule::CorridorException,
        Rule::RoadWaterConflict,
        Rule::RailWaterConflict,
        Rule::BridgeDeckFarFromGround,
        Rule::BridgePainted,
        Rule::BridgeClearanceImplausible,
        Rule::VegetationModelMissing,
        Rule::VegetationModelUntagged,
        Rule::TreeOnRoad,
        Rule::TreeInWater,
        Rule::TreeOnRail,
        Rule::TreeInBuilding,
        Rule::TreeAboveTreeLine,
        Rule::VegetationFollowersDropped,
        Rule::WaterwayReversed,
        Rule::WaterwayTunnelOmitted,
        Rule::WaterwayLoopCut,
        Rule::WaterwayUphill,
        Rule::LakeTooShallow,
        Rule::LakeLeftOut,
        Rule::RiverWiderThanPieces,
        Rule::WaterLeak,
        Rule::WaterStep,
        Rule::WaterCorner,
        Rule::WaterClearance,
        Rule::WaterAboveRoad,
        Rule::BridgeEndHole,
        Rule::RiverClosed,
        Rule::WaterCrossingClosed,
        Rule::PowerLineInterrupted,
        Rule::PowerSpanWithoutWires,
        Rule::PowerWireLow,
        Rule::PowerWireThroughTower,
        Rule::ForestObjectLeftOut,
        Rule::LandmarkDropped,
        Rule::BuildingNoFreeEntrance,
        Rule::BuildingPadAtLimit,
        Rule::BuildingCategoryWithoutModel,
        Rule::BuildingModelMissing,
        Rule::BuildingStep,
        Rule::BuildingCheck,
    ];

    /// Whether only `naves build` reports the rule (it needs work that the roads views do not do), so that the
    /// GUI findings and the MCP `validation_list` never list it.
    #[must_use]
    pub fn is_build_only(self) -> bool {
        matches!(
            self,
            Rule::OsmSourceChanged
                | Rule::OsmSourcesChanged
                | Rule::RailGap
                | Rule::RailGrade
                | Rule::RailGradeChange
                | Rule::RoadRailConflict
                | Rule::RailEarthworkLarge
                | Rule::RailClearance
                | Rule::RailLevelCrossingStep
                | Rule::RailBridgeNotBuilt
                | Rule::RailKink
                | Rule::RailInWater
                | Rule::TrackbedGivesWay
                | Rule::RailTunnelOmitted
                | Rule::RailSwitchPlain
                | Rule::RailPointLost
                | Rule::RailStretchLost
                | Rule::RailPieceOnRoad
                | Rule::CorridorRoadDropped
                | Rule::CorridorInWater
                | Rule::CorridorKnot
                | Rule::CorridorEarthworkLarge
                | Rule::CorridorException
                | Rule::RoadWaterConflict
                | Rule::RailWaterConflict
                | Rule::BridgeDeckFarFromGround
                | Rule::BridgePainted
                | Rule::BridgeClearanceImplausible
                | Rule::VegetationModelMissing
                | Rule::VegetationModelUntagged
                | Rule::TreeOnRoad
                | Rule::TreeInWater
                | Rule::TreeOnRail
                | Rule::TreeInBuilding
                | Rule::TreeAboveTreeLine
                | Rule::VegetationFollowersDropped
                | Rule::WaterwayReversed
                | Rule::WaterwayTunnelOmitted
                | Rule::WaterwayLoopCut
                | Rule::WaterwayUphill
                | Rule::LakeTooShallow
                | Rule::LakeLeftOut
                | Rule::RiverWiderThanPieces
                | Rule::WaterLeak
                | Rule::WaterStep
                | Rule::WaterCorner
                | Rule::WaterClearance
                | Rule::WaterAboveRoad
                | Rule::BridgeEndHole
                | Rule::RiverClosed
                | Rule::WaterCrossingClosed
                | Rule::PowerLineInterrupted
                | Rule::PowerSpanWithoutWires
                | Rule::PowerWireLow
                | Rule::PowerWireThroughTower
                | Rule::ForestObjectLeftOut
                | Rule::LandmarkDropped
                | Rule::BuildingNoFreeEntrance
                | Rule::BuildingPadAtLimit
                | Rule::BuildingCategoryWithoutModel
                | Rule::BuildingModelMissing
                | Rule::BuildingStep
                | Rule::BuildingCheck
        )
    }

    /// The stable id of the rule.
    #[expect(clippy::too_many_lines, reason = "one arm for every rule")]
    #[must_use]
    pub fn id(self) -> &'static str {
        match self {
            Rule::RoadNotDrivable => "road_not_drivable",
            Rule::RoadMissesTerrain => "road_misses_terrain",
            Rule::PathTooSteep => "path_too_steep",
            Rule::RoadGrade => "road_grade",
            Rule::RoadGap => "road_gap",
            Rule::RoadKink => "road_kink",
            Rule::RoadInWater => "road_in_water",
            Rule::RoadConflict => "road_conflict",
            Rule::EarthworksCapped => "earthworks_capped",
            Rule::BankTooSteep => "bank_too_steep",
            Rule::OrphanedEdit => "orphaned_edit",
            Rule::JoinWithoutJunction => "join_without_junction",
            Rule::JunctionAngleOverlaid => "junction_angle_overlaid",
            Rule::OverlayEndShows => "overlay_end_shows",
            Rule::OverlayEndAbove => "overlay_end_above",
            Rule::TunnelOmitted => "tunnel_omitted",
            Rule::TunnelMadeUnderpass => "tunnel_made_underpass",
            Rule::BridgeLevelled => "bridge_levelled",
            Rule::BridgeCulverted => "bridge_culverted",
            Rule::RampDropped => "ramp_dropped",
            Rule::JunctionTooSteep => "junction_too_steep",
            Rule::RoadFarFromGround => "road_far_from_ground",
            Rule::RoadOverWater => "road_over_water",
            Rule::RoadDuplicateDropped => "road_duplicate_dropped",
            Rule::BridgeClearance => "bridge_clearance",
            Rule::BridgeBlocksRoad => "bridge_blocks_road",
            Rule::BridgeNotBuilt => "bridge_not_built",
            Rule::BridgeBuried => "bridge_buried",
            Rule::BridgePostFloats => "bridge_post_floats",
            Rule::BridgeEndStep => "bridge_end_step",
            Rule::RoadRoundaboutCollapsed => "road_roundabout_collapsed",
            Rule::RoadLoopCollapsed => "road_loop_collapsed",
            Rule::RoadSidepathDropped => "road_sidepath_dropped",
            Rule::RoadStubDropped => "road_stub_dropped",
            Rule::RoadIslandCollapsed => "road_island_collapsed",
            Rule::RoadIslandKept => "road_island_kept",
            Rule::RoadBypassDropped => "road_bypass_dropped",
            Rule::RoadBypassKept => "road_bypass_kept",
            Rule::RoadCarriagewaysMerged => "road_carriageways_merged",
            Rule::RoadCarriagewaysKept => "road_carriageways_kept",
            Rule::RoadJoinSquared => "road_join_squared",
            Rule::RoadJoinNotSquared => "road_join_not_squared",
            Rule::RoadJunctionsMerged => "road_junctions_merged",
            Rule::RoadJunctionsNotMerged => "road_junctions_not_merged",
            Rule::BridgeApproachMade => "bridge_approach_made",
            Rule::BridgeEndAtJunction => "bridge_end_at_junction",
            Rule::RoadCurveWidened => "road_curve_widened",
            Rule::RoadCurveTooTight => "road_curve_too_tight",
            Rule::RoadCurvePlanned => "road_curve_planned",
            Rule::RoadCurveNotPlanned => "road_curve_not_planned",
            Rule::LotSmoothed => "lot_smoothed",
            Rule::LotSurfaceOnly => "lot_surface_only",
            Rule::LotExcluded => "lot_excluded",
            Rule::LotSteep => "lot_steep",
            Rule::LotMoveLimited => "lot_move_limited",
            Rule::RoadInLotDropped => "road_in_lot_dropped",
            Rule::EditBroken => "edit_broken",
            Rule::EditOriginalChanged => "edit_original_changed",
            Rule::EditOutsideMap => "edit_outside_map",
            Rule::OsmSourceChanged => "osm_source_changed",
            Rule::OsmSourcesChanged => "osm_sources_changed",
            Rule::RailGap => "rail_gap",
            Rule::RailGrade => "rail_grade",
            Rule::RailGradeChange => "rail_grade_change",
            Rule::RoadRailConflict => "road_rail_conflict",
            Rule::RailEarthworkLarge => "rail_earthwork_large",
            Rule::RailClearance => "rail_clearance",
            Rule::RailLevelCrossingStep => "rail_level_crossing_step",
            Rule::RailBridgeNotBuilt => "rail_bridge_not_built",
            Rule::RailKink => "rail_kink",
            Rule::RailInWater => "rail_in_water",
            Rule::TrackbedGivesWay => "trackbed_gives_way",
            Rule::RailTunnelOmitted => "rail_tunnel_omitted",
            Rule::RailSwitchPlain => "rail_switch_plain",
            Rule::RailPointLost => "rail_point_lost",
            Rule::RailStretchLost => "rail_stretch_lost",
            Rule::RailPieceOnRoad => "rail_piece_on_road",
            Rule::CorridorRoadDropped => "corridor_road_dropped",
            Rule::CorridorInWater => "corridor_in_water",
            Rule::CorridorKnot => "corridor_knot",
            Rule::CorridorEarthworkLarge => "corridor_earthwork_large",
            Rule::CorridorException => "corridor_exception",
            Rule::RoadWaterConflict => "road_water_conflict",
            Rule::RailWaterConflict => "rail_water_conflict",
            Rule::BridgeDeckFarFromGround => "bridge_deck_far_from_ground",
            Rule::BridgePainted => "bridge_painted",
            Rule::BridgeClearanceImplausible => "bridge_clearance_implausible",
            Rule::VegetationModelMissing => "vegetation_model_missing",
            Rule::VegetationModelUntagged => "vegetation_model_untagged",
            Rule::TreeOnRoad => "tree_on_road",
            Rule::TreeInWater => "tree_in_water",
            Rule::TreeOnRail => "tree_on_rail",
            Rule::TreeInBuilding => "tree_in_building",
            Rule::TreeAboveTreeLine => "tree_above_tree_line",
            Rule::VegetationFollowersDropped => "vegetation_followers_dropped",
            Rule::WaterwayReversed => "waterway_reversed",
            Rule::WaterwayTunnelOmitted => "waterway_tunnel_omitted",
            Rule::WaterwayLoopCut => "waterway_loop_cut",
            Rule::WaterwayUphill => "waterway_uphill",
            Rule::LakeTooShallow => "lake_too_shallow",
            Rule::LakeLeftOut => "lake_left_out",
            Rule::RiverWiderThanPieces => "river_wider_than_pieces",
            Rule::WaterLeak => "water_leak",
            Rule::WaterStep => "water_step",
            Rule::WaterCorner => "water_corner",
            Rule::WaterClearance => "water_clearance",
            Rule::WaterAboveRoad => "water_above_road",
            Rule::BridgeEndHole => "bridge_end_hole",
            Rule::RiverClosed => "river_closed",
            Rule::WaterCrossingClosed => "water_crossing_closed",
            Rule::PowerLineInterrupted => "power_line_interrupted",
            Rule::PowerSpanWithoutWires => "power_span_without_wires",
            Rule::PowerWireLow => "power_wire_low",
            Rule::PowerWireThroughTower => "power_wire_through_tower",
            Rule::ForestObjectLeftOut => "forest_object_left_out",
            Rule::LandmarkDropped => "landmark_dropped",
            Rule::BuildingNoFreeEntrance => "building_no_free_entrance",
            Rule::BuildingPadAtLimit => "building_pad_at_limit",
            Rule::BuildingCategoryWithoutModel => "building_category_without_model",
            Rule::BuildingModelMissing => "building_model_missing",
            Rule::BuildingStep => "building_step",
            Rule::BuildingCheck => "building_check",
        }
    }
}

/// One thing that is wrong, and where.
#[derive(Debug, Clone, PartialEq)]
pub struct Violation {
    /// What it is about.
    pub rule: Rule,
    /// Where, in map metres.
    pub at: (f64, f64),
    /// What is wrong, for people.
    pub message: String,
}

fn violation(rule: Rule, at: (f64, f64), message: String) -> Violation {
    Violation { rule, at, message }
}

/// What the vegetation checks read besides the plants: the altitude bands, the ground, the tree line and the tags.
#[derive(Clone, Copy)]
pub struct VegetationChecks<'a> {
    /// The altitude bands of the project.
    pub bands: &'a [Band],
    /// The ground as built.
    pub hm: &'a Heightmap,
    /// The map's scales.
    pub scale: &'a Scale,
    /// The seed, hemisphere and tree-line profile.
    pub wander: Wander,
    /// The tags of the plant models.
    pub tags: &'a BTreeMap<String, TreeTags>,
}

/// The findings about the vegetation of a finished build: a plant inside the outline of a road, path, water bank,
/// rail bed, building, lot, bridge deck, placed model, ski piste or aeroway (the exclusion mask failed: `tree_on_road`,
/// `tree_in_water`, `tree_on_rail`, `tree_in_building`; piste and aeroway count as `tree_in_building`), a tree
/// where the altitude bands let none grow (`tree_above_tree_line`: no band with trees can be picked at its effective
/// height, design 9.5; the Kampfzone of a belt of bushes over the last tree band allows single trees, and the belt holds the small pines of the `dwarf_pine` fill and nothing else with a trunk, design 9.6), and, when `report` counts any, one `vegetation_followers_dropped` at the worst site. Bushes get the
/// mask findings only: scrub, hedges and the like are not placed by band. `tags` says which model is a tree; a model
/// it does not know gets the mask findings only. Where shapes overlap the mask names the deepest one, so a plant is
/// reported once. One mask query per plant.
#[must_use]
pub fn check_vegetation(
    trees: &[PlacedObject],
    mask: &ExclusionMask,
    ground: &VegetationChecks<'_>,
    report: &VegetationReport,
) -> Vec<Violation> {
    let VegetationChecks {
        bands,
        hm,
        scale,
        wander,
        tags,
    } = *ground;
    let mut out = Vec::new();
    for tree in trees {
        let at = (tree.x, tree.y);
        let inside = mask
            .nearest(at, 0.0)
            .filter(|&(_, distance)| distance < 0.0)
            .and_then(|(kind, _)| match kind {
                KeepKind::Road => Some((Rule::TreeOnRoad, "a road")),
                KeepKind::Path => Some((Rule::TreeOnRoad, "a path")),
                KeepKind::WaterBank => Some((Rule::TreeInWater, "water")),
                KeepKind::RailBed => Some((Rule::TreeOnRail, "a rail bed")),
                KeepKind::Building => Some((Rule::TreeInBuilding, "a building")),
                KeepKind::Entrance => Some((
                    Rule::TreeInBuilding,
                    "the ground in front of an entrance",
                )),
                KeepKind::Lot => Some((Rule::TreeInBuilding, "a lot")),
                KeepKind::Deck => Some((Rule::TreeInBuilding, "a bridge deck")),
                KeepKind::PlacedModel => Some((Rule::TreeInBuilding, "a placed model")),
                KeepKind::Piste => Some((Rule::TreeInBuilding, "a ski piste")),
                KeepKind::Aeroway => Some((Rule::TreeInBuilding, "an aeroway")),
                // lines that plants may stand under (scrub under power lines) or that are kept free by distance only
                KeepKind::PowerLine
                | KeepKind::MinorPowerLine
                | KeepKind::Aerialway
                | KeepKind::Cutline
                | KeepKind::PowerPole
                // the stage takes the plants there away itself; a tree the user put there stays
                | KeepKind::ForestObject
                | KeepKind::Rock
                | KeepKind::Cross
                | KeepKind::StandView => None,
            });
        if let Some((rule, what)) = inside {
            out.push(violation(
                rule,
                at,
                format!("A plant ({}) stands in {what}", tree.model),
            ));
        }
        let is_tree = tags
            .get(&tree.model.to_lowercase())
            .is_some_and(|t| t.kind == Kind::Tree);
        if is_tree {
            let effective = effective_height_m(hm, scale, at, wander);
            // only the small pines of the belt (the Scots pines of size 1) stand in it, whichever fill they belong to
            // (the dwarf-pine fill, scrub); the Kampfzone's trees are the band's and the forest's trees stay below the
            // line
            let dwarf_pine = tags
                .get(&tree.model.to_lowercase())
                .is_some_and(|t| t.species == DWARF_PINE_SPECIES && t.size == 1);
            let allowed = tree_may_grow_at(bands, wander.profile, effective)
                || (dwarf_pine && belt_may_hold_at(bands, effective));
            if !allowed {
                out.push(violation(
                    Rule::TreeAboveTreeLine,
                    at,
                    format!(
                        "A tree ({}) stands at an effective height of {effective:.0} m, where the altitude bands let no tree grow",
                        tree.model
                    ),
                ));
            }
        }
    }
    if report.followers_dropped > 0 {
        let at = report.followers_dropped_site.unwrap_or((0.0, 0.0));
        let count = report.followers_dropped;
        let (things, verb) = if count == 1 {
            ("hedge, row or single tree lost", "its")
        } else {
            ("hedges, rows or single trees lost", "their")
        };
        out.push(violation(
            Rule::VegetationFollowersDropped,
            at,
            format!(
                "{count} {things} a part or all of {verb} length for want of a free place beside the road, rail or water as built; the line with the longest dropped part begins here"
            ),
        ));
    }
    out
}

/// The findings about the hand-made edits: `edit_broken` (a way that uses a node with no position, left out),
/// `edit_original_changed` (the OSM original changed or is gone; the edit is applied anyway) and, for each way in
/// `outside` (its id and the `(lat, lon)` of its first node), `edit_outside_map`. The position is the one in the
/// report projected with `frame`; one that cannot be projected is placed at `(0.0, 0.0)` and the message says so.
/// The terrain edits add `edit_outside_map` for a stroke or shape with no geometry on the map and `edit_broken`
/// for a shape whose way is gone.
#[must_use]
pub fn edit_violations(
    report: &EditReport,
    outside: &[(ElementId, (f64, f64))],
    terrain: &TerrainReport,
    frame: &MapGeo,
) -> Vec<Violation> {
    let place = |(lat, lon): (f64, f64)| match frame.to_map(lat, lon) {
        Ok(at) => (at, String::new()),
        Err(_) => (
            (0.0, 0.0),
            " (its position cannot be projected, so it is shown at 0, 0)".to_string(),
        ),
    };
    let mut out = Vec::new();
    for (issue, position) in &report.issues {
        let (at, note) = place(*position);
        let (rule, message) = match issue {
            EditIssue::Broken { way, node } => (
                Rule::EditBroken,
                format!(
                    "Edited way {way} is left out: its node {node} has no position (no node edit and no way of \
                     the extract has it); draw the way again or remove the edit{note}"
                ),
            ),
            EditIssue::OriginalChanged { way } => (
                Rule::EditOriginalChanged,
                format!(
                    "Edited way {way}: the OSM original changed since the edit; the edit is applied, look at the \
                     way if it still is what you meant{note}"
                ),
            ),
            EditIssue::OriginalGone { way } => (
                Rule::EditOriginalChanged,
                format!(
                    "Edited way {way}: the OSM original is not in the extract any more; the edit is applied, \
                     remove it if the way is not wanted{note}"
                ),
            ),
        };
        out.push(violation(rule, at, message));
    }
    for (way, position) in outside {
        let (at, note) = place(*position);
        out.push(violation(
            Rule::EditOutsideMap,
            at,
            format!(
                "Edited way {way} lies outside the map: none of its nodes is on it, so it is not built; move \
                 it onto the map or remove the edit{note}"
            ),
        ));
    }
    for (issue, position) in &terrain.issues {
        let (at, note) = place(*position);
        let (rule, message) = match issue {
            TerrainIssue::Outside { id } => (
                Rule::EditOutsideMap,
                format!(
                    "Terrain edit {id} lies outside the map: none of it is on the map, so it changes nothing; move \
                     it onto the map or remove it{note}"
                ),
            ),
            TerrainIssue::Detached { id, way } => (
                Rule::EditBroken,
                format!(
                    "Terrain edit {id} belongs to way {way}, which is gone; it changes nothing, remove it or \
                     draw the way again{note}"
                ),
            ),
        };
        out.push(violation(rule, at, message));
    }
    out
}

/// The findings about the models and bridges of `edits/objects.toml`, each with the entry's id and its `(lat, lon)`:
/// `edit_outside_map` for a placed model (`models_outside`) or a bridge replacement (`bridges_outside`) that lies
/// outside the map, and `edit_broken` for a bridge replacement (`bridges_broken`) that finds no bridge. None of them
/// is built, and none is taken out of the file. The position is projected with `frame`; one that cannot be projected
/// is placed at `(0.0, 0.0)` and the message says so.
#[must_use]
pub fn object_violations(
    models_outside: &[(u64, (f64, f64))],
    bridges_outside: &[(u64, (f64, f64))],
    bridges_broken: &[(u64, (f64, f64))],
    frame: &MapGeo,
) -> Vec<Violation> {
    let place = |(lat, lon): (f64, f64)| match frame.to_map(lat, lon) {
        Ok(at) => (at, String::new()),
        Err(_) => (
            (0.0, 0.0),
            " (its position cannot be projected, so it is shown at 0, 0)".to_string(),
        ),
    };
    let mut out = Vec::new();
    for (id, position) in models_outside {
        let (at, note) = place(*position);
        out.push(violation(
            Rule::EditOutsideMap,
            at,
            format!(
                "Placed model {id} lies outside the map: it is not built; move it onto the map or remove it{note}"
            ),
        ));
    }
    for (id, position) in bridges_outside {
        let (at, note) = place(*position);
        out.push(violation(
            Rule::EditOutsideMap,
            at,
            format!(
                "Bridge replacement {id} lies outside the map: it is not built; move it onto the map or remove it{note}"
            ),
        ));
    }
    for (id, position) in bridges_broken {
        let (at, note) = place(*position);
        out.push(violation(
            Rule::EditBroken,
            at,
            format!(
                "Bridge replacement {id} finds no bridge within 25 m: the bridge is built as generated; move the \
                 entry onto a bridge or remove it{note}"
            ),
        ));
    }
    out
}

/// The roads that miss what they have to meet (`road_gap`), the ones that meet a bridge turned (`road_kink`) and the
/// ends under other roads that show (`overlay_end_shows`).
fn meeting_violations(net: &PlacedNetwork) -> Vec<Violation> {
    let mut out = Vec::new();
    out.extend(net.gaps.iter().map(|g| {
        violation(
            Rule::RoadGap,
            g.at,
            if g.short_of_road {
                format!(
                    "The end of road {} does not reach the road it ends under: {:.1} m short",
                    g.stretch, g.gap_m
                )
            } else if g.nothing_placed {
                format!(
                    "Road {} has no pieces: nothing could be placed on its {:.1} m",
                    g.stretch, g.gap_m
                )
            } else {
                format!(
                    "Road {} misses what it has to meet by {:.1} m",
                    g.stretch, g.gap_m
                )
            },
        )
    }));
    out.extend(net.kinks.iter().map(|k| {
        violation(
            Rule::RoadKink,
            k.at,
            format!(
                "Road {} meets its bridge {:.1} degrees off the deck's heading",
                k.stretch, k.heading_error_deg
            ),
        )
    }));
    out.extend(net.ends_showing.iter().map(|e| {
        let message = format!(
            "The end of road {} shows {:.1} m beyond the edge of the road it ends under: they meet at {:.0} degrees",
            e.stretch, e.shows_m, e.angle_deg
        );
        violation(Rule::OverlayEndShows, e.at, message)
    }));
    out
}

/// The heading change, in degrees, that is a kink where two pieces of a rail meet (`rail_kink`). The fit joins rail
/// pieces pose to pose, so a change this size only comes from a join that could not be made that way.
pub const RAIL_KINK_DEG: f64 = 1.0;

/// The heading change, in degrees, above which a broken join is a corner of the data (a `rail_gap` of its own, no `rail_kink`):
/// no piece set turns that much within the lateral tolerance, so the stretch cannot continue the track before it however it is
/// led in.
pub const RAIL_CORNER_DEG: f64 = 20.0;

/// How far apart, in metres, a line is looked at for `rail_in_water`: a lake narrower than this may slip between two
/// samples, as a road piece (25 m apart) may.
pub const RAIL_WATER_STEP_M: f64 = 5.0;

/// The findings at the joins of the placed rail `lines`: where one piece or one stretch of a line meets the next,
/// `rail_gap` when the end of the one is more than `closure_m` from the start of the other, and `rail_kink` when their
/// headings differ by more than [`RAIL_KINK_DEG`] (both may be told for one join). A line's first stretch has no
/// join before it, a switch (stretches that start on their own) and a stretch that was left out are no join.
#[must_use]
pub fn rail_join_violations(
    lines: &[RailLine],
    closure_m: &dyn Fn(crate::catalog::Family) -> f64,
) -> Vec<Violation> {
    let mut out = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        // a diverging stretch that arrives at a turnout it was not started from: its heading at the branch end, or that it
        // is not tied to the turnout at all
        for tie in &line.ties {
            match tie.kink_deg {
                Some(kink) if kink > RAIL_KINK_DEG => out.push(violation(
                    Rule::RailKink,
                    tie.at,
                    format!(
                        "railway stretch {} arrives {kink:.1} degrees off the heading of the branch end of the turnout at switch node {}",
                        line.stretch, tie.node
                    ),
                )),
                None => out.push(violation(
                    Rule::RailGap,
                    tie.at,
                    format!(
                        "railway stretch {} is not joined to the turnout at switch node {}: it was fitted before the turnout was placed",
                        line.stretch, tie.node
                    ),
                )),
                Some(_) => {}
            }
        }
        // only a stretch that started again on its own line is a join the fit could not make pose to pose; the
        // others start at the exact end pose of the track before them
        let Some((at, gap)) = line.broken_join else {
            continue;
        };
        let overlap = if line.after_turnout {
            " (after the turnout's port)"
        } else {
            ""
        };
        // the closure of the set the stretch was placed with
        let closure = line.outcome.as_ref().map_or(0.0, |p| closure_m(p.set));
        let turn = rail_join_turn_deg(lines, i);
        // a corner of the data that no piece turns and that the lead-in could not round: one finding, not a gap and a kink
        if let Some(corner) = turn.filter(|t| *t > RAIL_CORNER_DEG) {
            out.push(violation(
                Rule::RailGap,
                at,
                format!(
                    "railway stretch {} cannot continue the track before it: the heading changes by {corner:.0} degrees there, more than the pieces of the set turn within the tolerance; it starts again on its own line where that track ends{overlap}",
                    line.stretch
                ),
            ));
            continue;
        }
        if gap > closure {
            out.push(violation(
                Rule::RailGap,
                at,
                format!(
                    "railway stretch {} cannot continue the track before it: it starts {gap:.2} m from where that track ends{overlap}",
                    line.stretch
                ),
            ));
        }
        if let Some(turn) = turn.filter(|t| *t > RAIL_KINK_DEG) {
            out.push(violation(
                Rule::RailKink,
                at,
                format!(
                    "railway stretch {} starts {turn:.1} degrees off the heading of the track before it",
                    line.stretch
                ),
            ));
        }
    }
    out
}

/// How far, in degrees, the first piece of the stretch `lines[i]` turns from the end of the track before it: the stretch before
/// it in the list, except at a branch end of a turnout (the list has the line it branches from elsewhere). `None` for the first
/// stretch, a branch, or where either has no pieces.
#[must_use]
pub fn rail_join_turn_deg(lines: &[RailLine], i: usize) -> Option<f64> {
    let line = lines.get(i)?;
    let before = i
        .checked_sub(1)
        .filter(|_| !line.branch)
        .and_then(|p| lines.get(p))
        .and_then(|p| p.outcome.as_ref().ok())?;
    let after = line.outcome.as_ref().ok().and_then(|p| p.pieces.first())?;
    Some(
        ((after.start.heading - before.end.heading + std::f64::consts::PI)
            .rem_euclid(std::f64::consts::TAU)
            - std::f64::consts::PI)
            .to_degrees()
            .abs(),
    )
}

/// The `rail_switch_plain` findings: one for each switch of `lines` that got no turnout although the line goes on through it,
/// at the switch, with the reason.
#[must_use]
pub fn rail_switch_violations(lines: &[RailLine]) -> Vec<Violation> {
    lines
        .iter()
        .filter_map(|line| {
            let plain = line.plain_switch.as_ref()?;
            Some(violation(
                Rule::RailSwitchPlain,
                plain.at,
                format!(
                    "railway switch at node {} got no turnout: {}; its stretches stay plain track",
                    plain.node, plain.reason
                ),
            ))
        })
        .collect()
}

/// The `rail_in_water` findings: for each of `lines` (an id and the points of the line, in map metres), each run along
/// it, looked at every [`RAIL_WATER_STEP_M`], that `in_water` says is in water, at the first point of the run. Pass only
/// lines that lie on the ground (no bridge, no tunnel).
#[must_use]
pub fn rail_in_water_violations(
    lines: &[(&str, &[(f64, f64)])],
    in_water: &dyn Fn((f64, f64)) -> bool,
) -> Vec<Violation> {
    let mut out = Vec::new();
    for (id, points) in lines {
        let mut samples: Vec<(f64, f64)> = Vec::new();
        for pair in points.windows(2) {
            let [a, b] = pair else { continue };
            let length = (b.0 - a.0).hypot(b.1 - a.1);
            if !length.is_finite() {
                continue;
            }
            // a count of looks, at most 10 000 for a segment (a line of 50 km), whatever its length
            let looks = (length / RAIL_WATER_STEP_M).ceil().clamp(1.0, 10_000.0);
            let mut k = 0.0;
            while k < looks {
                let t = k / looks;
                samples.push((a.0 + t * (b.0 - a.0), a.1 + t * (b.1 - a.1)));
                k += 1.0;
            }
        }
        samples.extend(points.last().copied());
        let mut wet = false;
        for at in samples {
            let now = in_water(at);
            if now && !wet {
                out.push(violation(
                    Rule::RailInWater,
                    at,
                    format!("Railway {id} stands in water with no bridge over it"),
                ));
            }
            wet = now;
        }
    }
    out
}

/// The `rail_tunnel_omitted` findings: one for each run of tunnel stretches of `stretches` that meet end to end, at
/// the first point of the run (the stretch with the lowest id), naming its stretches.
#[must_use]
pub fn rail_tunnel_violations(stretches: &[Stretch]) -> Vec<Violation> {
    let mut tunnels: Vec<&Stretch> = stretches.iter().filter(|s| s.tunnel).collect();
    tunnels.sort_by(|a, b| a.id.cmp(&b.id));
    // runs: stretches that share an end node (not a cut end) are one tunnel
    let mut group: Vec<usize> = (0..tunnels.len()).collect();
    for i in 0..tunnels.len() {
        for j in i + 1..tunnels.len() {
            let (Some(a), Some(b)) = (tunnels.get(i), tunnels.get(j)) else {
                continue;
            };
            let shared = [a.start, a.end]
                .iter()
                .any(|n| *n != crate::roadnet::NO_NODE && (*n == b.start || *n == b.end));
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
    for (i, stretch) in tunnels.iter().enumerate() {
        if group.get(i) != Some(&i) {
            continue;
        }
        let members: Vec<&str> = tunnels
            .iter()
            .enumerate()
            .filter(|(k, _)| group.get(*k) == Some(&i))
            .map(|(_, s)| s.id.as_str())
            .collect();
        out.push(violation(
            Rule::RailTunnelOmitted,
            stretch.points.first().copied().unwrap_or_default(),
            format!(
                "railway tunnel {} is not built: the line is left out there",
                members.join(", ")
            ),
        ));
    }
    out
}

/// The `bridge_deck_far_from_ground` findings of `decks` (see [`crate::bridgeground::decks_far_from_ground`]): one for
/// each bridge, at the end of its deck that is furthest over its limit. The build reports them; they change nothing.
#[must_use]
pub fn deck_far_violations(decks: &[crate::bridgeground::DeckAboveGround]) -> Vec<Violation> {
    decks
        .iter()
        .map(|d| {
            violation(
                Rule::BridgeDeckFarFromGround,
                d.at,
                format!(
                    "The deck of bridge {} ends {:.1} m above the ground; {:.1} m is the most it can stand there: look at the bridge and the roads around it",
                    d.stretch, d.above_m, d.limit_m
                ),
            )
        })
        .collect()
}

/// The `bridge_painted` findings of `bridges` (see [`crate::features::painted_bridges`]). The build reports them; they
/// change nothing.
#[must_use]
pub fn painted_bridge_violations(bridges: &[(i64, (f64, f64))]) -> Vec<Violation> {
    bridges
        .iter()
        .map(|&(way, at)| {
            violation(
                Rule::BridgePainted,
                at,
                format!(
                    "Bridge {way} is not built: its way is a driveway or parking aisle that joins no two roads, or a demanding mountain hiking trail (sac_scale), which is only painted on the ground. For a road with a bridge draw it in the editor, or take the tag service or sac_scale off the way in edits/ways.toml"
                ),
            )
        })
        .collect()
}

/// The `bridge_clearance_implausible` findings: every clearance of `clearances` above its
/// [`crate::profile::Clearance::plausible_max_m`]. The build reports them; they change nothing.
#[must_use]
pub fn implausible_clearance_violations(
    clearances: &[crate::profile::Clearance],
) -> Vec<Violation> {
    clearances
        .iter()
        .filter(|c| c.reached > c.plausible_max_m())
        .map(|c| {
            violation(
                Rule::BridgeClearanceImplausible,
                c.at,
                format!(
                    "A bridge clears the {} below by {:.1} m, more than the {:.1} m a deck over it can: look at the bridge and the roads around it",
                    if c.rail { "line" } else { "road" },
                    c.reached,
                    c.plausible_max_m()
                ),
            )
        })
        .collect()
}

/// How much of the depth an end under an overlay is asked for may be lost before it is reported, in metres: the
/// joint that holds such an end at the band's edge lies five centimetres inside the band (`overlay_joints` holds it
/// there), so a road that climbs steeply over its last centimetres is a millimetre or two above the plane where it
/// leaves the band, and a road held with one of its own joints instead of a new one rather more.
const OVERLAY_END_TOL_M: f64 = 0.02;

/// How far a road of another level may lie from an overlay's plane and still be taken for the road that runs on
/// there, in metres. A crossing whose plane is given (a levelled crossing) may join two roads this far apart (up to
/// [`crate::bridgekind::LEVEL_MAX_M`]); the plane of an overlay that is solved is the ground under the crossing,
/// which the road that runs on is held to, so it is a metre at most.
const OVERLAY_LEVEL_M: f64 = 1.5;

/// The ends of roads under the road that runs on at an overlay (`Rule::OverlayEndAbove`): where one leaves the top
/// road's band, its surface is compared with the top road's surface there. It has to lie
/// [`crate::roadplace::OVERLAY_DROP_M`] under it; where it lies above it, or less than that under it, the height
/// solve could not hold it there (a levelled crossing whose plane is given, a piece that cannot follow the plane)
/// and its last metres rise through the road above.
///
/// An end that a family's end cap ends is read at the cap's opaque edge instead, at its centre and across it from
/// corner to corner where the road above still lies over it: the faded part of a cap is meant to lie on that road,
/// so it is not judged here, and the opaque edge is off the road unless the cap was too short for the angle.
fn end_above_violations(
    net: &PlacedNetwork,
    profiles: &Profiles,
    junctions: &Junctions,
) -> Vec<Violation> {
    let mut out = Vec::new();
    for junction in junctions
        .points
        .iter()
        .filter(|j| j.kind == JunctionKind::Overlay)
    {
        let radius = junction.patch_m;
        if radius <= 0.0 {
            continue;
        }
        let across = |p: (f64, f64)| match junction.tilt_axis {
            Some((ux, uy)) => ((p.0 - junction.at.0) * uy - (p.1 - junction.at.1) * ux).abs(),
            None => (p.0 - junction.at.0).hypot(p.1 - junction.at.1),
        };
        let planted = |strip: &crate::profile::RoadStrip| {
            strip
                .slots
                .iter()
                .any(|slot| stretch_parts(net, *slot).any(|id| junction.lower.contains(id)))
        };
        // the road that runs on: the one that passes the patch, is not under the other and lies at the junction's
        // plane (a road that only passes nearby, on a bank or a bridge above, is another level and not this road)
        let plane = junction.height;
        let level = if junction.fixed {
            crate::bridgekind::LEVEL_MAX_M
        } else {
            OVERLAY_LEVEL_M
        };
        let top = profiles
            .strips
            .iter()
            .filter(|strip| !planted(strip))
            .filter_map(|strip| nearest_on_strip(strip, junction.at).map(|(d, h)| (d, h, strip)))
            .filter(|(d, _, _)| *d <= radius)
            .filter(|(_, h, _)| (h - plane).abs() <= level)
            .min_by(|a, b| a.0.total_cmp(&b.0));
        let Some((_, _, top)) = top else {
            continue;
        };
        for strip in profiles.strips.iter().filter(|strip| planted(strip)) {
            let (Some(first), Some(last)) = (strip.joints.first(), strip.joints.last()) else {
                continue;
            };
            let reach = radius + HOLD_M;
            let (from, forward) =
                if (first.0 - junction.at.0).hypot(first.1 - junction.at.1) <= reach {
                    (0, true)
                } else if (last.0 - junction.at.0).hypot(last.1 - junction.at.1) <= reach {
                    (strip.joints.len().saturating_sub(1), false)
                } else {
                    // a road that only passes under the top road, cut at both sides of it
                    continue;
                };
            let read = if let Some((opaque, far, cap)) = cap_ends(net, strip, from) {
                cap_room(strip, (opaque, far), &cap, top, junction, reach)
                    .map(|(room, at)| (room, at, true))
            } else {
                let Some((at, under)) = band_leave(strip, from, forward, &across, radius) else {
                    continue;
                };
                // a road that leaves the band far from the crossing runs along the other one rather than ending
                // on it; there the two surfaces are not above each other and the road above may be off its plane
                if (at.0 - junction.at.0).hypot(at.1 - junction.at.1) > reach {
                    continue;
                }
                let Some((_, above)) = nearest_on_strip(top, at) else {
                    continue;
                };
                Some((above - under, at, false))
            };
            let Some((room, at, capped)) = read else {
                continue;
            };
            if room >= OVERLAY_DROP_M - OVERLAY_END_TOL_M {
                continue;
            }
            let ending = nearest_stretches(net, strip, at)
                .first()
                .copied()
                .unwrap_or("?");
            let running = nearest_stretches(net, top, at)
                .first()
                .copied()
                .unwrap_or("?");
            let end = if capped { "end cap" } else { "end" };
            let message = if room <= 0.0 {
                format!(
                    "The {end} of road {ending} lies {:.2} m above road {running} that runs on over it",
                    -room
                )
            } else {
                format!(
                    "The {end} of road {ending} lies {room:.2} m under road {running} that runs on over it, {OVERLAY_DROP_M:.2} m is wanted"
                )
            };
            out.push(violation(Rule::OverlayEndAbove, at, message));
        }
    }
    out
}

/// The place on the centre line of `strip` nearest `point`, how far it lies from it and the strip's height there.
fn nearest_on_strip(strip: &crate::profile::RoadStrip, point: (f64, f64)) -> Option<(f64, f64)> {
    let mut best: Option<(f64, f64)> = None;
    for pair in strip.joints.windows(2) {
        let [a, b] = pair else { continue };
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let length2 = dx * dx + dy * dy;
        let t = if length2 > 0.0 {
            (((point.0 - a.0) * dx + (point.1 - a.1) * dy) / length2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let distance = (a.0 + t * dx - point.0).hypot(a.1 + t * dy - point.1);
        if best.is_none_or(|(nearest, _)| distance <= nearest) {
            best = Some((distance, a.2 + t * (b.2 - a.2)));
        }
    }
    best
}

/// The joints of the end cap of `strip`, if the strip ends at joint `from` with a cap: the one at its opaque edge
/// (one joint along from `from`, towards the road the strip is made of) and the one at its fully faded edge, with the
/// shape of the cap.
fn cap_ends(
    net: &PlacedNetwork,
    strip: &crate::profile::RoadStrip,
    from: usize,
) -> Option<(usize, usize, CapShape)> {
    let segment = if from == 0 {
        0
    } else {
        strip.slots.len().checked_sub(1)?
    };
    let road = net.roads.get(*strip.slots.get(segment)?)?;
    if road.kind != PlacedKind::EndCap {
        return None;
    }
    let joints = (0, strip.joints.len().checked_sub(1)?);
    let (opaque, far) = if from == 0 {
        (1, joints.0)
    } else {
        (strip.joints.len().checked_sub(2)?, joints.1)
    };
    let (from, to) = (strip.joints.get(opaque)?, strip.joints.get(far)?);
    let len = (to.0 - from.0).hypot(to.1 - from.1);
    Some((
        opaque,
        far,
        CapShape::of_model(road.family, &road.model, len),
    ))
}

/// How deep the line that places the end cap of `strip`, whose opaque edge is joint `opaque` and whose fully faded
/// edge is joint `far`, lies under the road `top`, negative where it lies above that road: the cap's visible line, or
/// its fully faded edge for a dirt or gravel road (`overlay_end`), interpolated along the cap from its opaque edge,
/// and the place it lies at. `None` where that line does not lie over the road `top` or the centre of the cap's
/// opaque edge is far from the crossing (the cap's line is the end of the road, not its opaque edge).
fn cap_room(
    strip: &crate::profile::RoadStrip,
    (opaque, far): (usize, usize),
    cap: &CapShape,
    top: &crate::profile::RoadStrip,
    junction: &Junction,
    reach: f64,
) -> Option<(f64, (f64, f64))> {
    let from = *strip.joints.get(opaque)?;
    let to = *strip.joints.get(far)?;
    let join = (from.0, from.1);
    let (dx, dy) = (join.0 - junction.at.0, join.1 - junction.at.1);
    if dx.hypot(dy) > reach {
        return None;
    }
    let len = (to.0 - from.0).hypot(to.1 - from.1);
    let t = if len > 0.0 {
        (cap.anchor_m() / len).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let at = (
        from.0 + t * (to.0 - from.0),
        from.1 + t * (to.1 - from.1),
        from.2 + t * (to.2 - from.2),
    );
    let (distance, above) = nearest_on_strip(top, (at.0, at.1))?;
    (distance <= top.half_width).then_some((above - at.2, (at.0, at.1)))
}

/// Where `strip` leaves the band (`across` reaching `radius`) on its way in from joint `from`, heading `forward`
/// towards higher joint indices or back: the point and the strip's height there.
fn band_leave(
    strip: &crate::profile::RoadStrip,
    from: usize,
    forward: bool,
    across: &dyn Fn((f64, f64)) -> f64,
    radius: f64,
) -> Option<((f64, f64), f64)> {
    let mut here = *strip.joints.get(from)?;
    let mut index = from;
    loop {
        let stepped = if forward {
            index.checked_add(1)
        } else {
            index.checked_sub(1)
        };
        let next = stepped.and_then(|next| strip.joints.get(next).map(|joint| (next, *joint)))?;
        let (next_index, joint) = next;
        let (inside, outside) = (across((here.0, here.1)), across((joint.0, joint.1)));
        if inside < radius && outside >= radius && (outside - inside).abs() > 1e-9 {
            let t = (radius - inside) / (outside - inside);
            let at = (
                here.0 + t * (joint.0 - here.0),
                here.1 + t * (joint.1 - here.1),
            );
            let height = here.2 + t * (joint.2 - here.2);
            return Some((at, height));
        }
        index = next_index;
        here = joint;
    }
}

/// A bridge that clears the road below by less than it should.
fn clearance_violations(profiles: &Profiles) -> Vec<Violation> {
    profiles
        .clearances
        .iter()
        .filter(|c| c.reached < c.wanted - CLEARANCE_TOLERANCE_M)
        .map(|c| {
            violation(
                if c.rail {
                    Rule::RailClearance
                } else {
                    Rule::BridgeClearance
                },
                c.at,
                format!(
                    "A bridge clears the {} below by only {:.1} m, the minimum is {:.1} m",
                    if c.rail { "line" } else { "road" },
                    c.reached,
                    c.wanted
                ),
            )
        })
        .collect()
}

fn length_of(check: &PieceCheck) -> f64 {
    (check.end.0 - check.start.0).hypot(check.end.1 - check.start.1)
}

/// Neighbouring pieces that cannot be driven make one violation, with the length and the steepest grade.
fn not_drivable(net: &PlacedNetwork, pieces: &[PieceCheck]) -> Vec<Violation> {
    let by_slot: BTreeMap<usize, &PieceCheck> = pieces.iter().map(|p| (p.slot, p)).collect();
    let mut out = Vec::new();
    for chain in &net.chains {
        let mut run: Vec<&PieceCheck> = Vec::new();
        let mut flush = |run: &mut Vec<&PieceCheck>| {
            if let Some(first) = run.first() {
                let length: f64 = run.iter().map(|p| length_of(p)).sum();
                let grade = run.iter().map(|p| p.grade).fold(0.0, f64::max);
                let fall = run.iter().map(|p| p.cross_fall).fold(0.0, f64::max);
                let mut message =
                    format!("Not drivable: {:.0} % over {length:.0} m", grade * 100.0);
                if fall > CROSS_FALL_LIMIT {
                    message = format!("{message} (and {:.0} % across)", fall * 100.0);
                }
                out.push(violation(Rule::RoadNotDrivable, first.start, message));
            }
            run.clear();
        };
        for slot in chain {
            match by_slot.get(slot) {
                Some(piece) if piece.state == DriveState::NotDrivable => run.push(piece),
                _ => flush(&mut run),
            }
        }
        flush(&mut run);
    }
    out
}

fn ring_contains(ring: &[(f64, f64)], point: (f64, f64)) -> bool {
    let mut inside = false;
    for pair in ring.windows(2) {
        let [(lat_a, lon_a), (lat_b, lon_b)] = pair else {
            continue;
        };
        if (*lat_a > point.0) != (*lat_b > point.0) {
            let at = lon_a + (point.0 - lat_a) / (lat_b - lat_a) * (lon_b - lon_a);
            if point.1 < at {
                inside = !inside;
            }
        }
    }
    inside
}

/// A box `(min lat, max lat, min lon, max lon)`.
pub(crate) type Bounds = (f64, f64, f64, f64);

/// The box around the outer ring of a polygon: `(min lat, max lat, min lon, max lon)`.
pub(crate) fn outer_bounds(polygon: &LandPolygon) -> Bounds {
    polygon.outer.iter().fold(
        (
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
        ),
        |(lat0, lat1, lon0, lon1), &(lat, lon)| {
            (lat0.min(lat), lat1.max(lat), lon0.min(lon), lon1.max(lon))
        },
    )
}

/// Whether a position lies in one of the lakes, each given with the box around its outer ring: a position
/// outside the box is not in the lake, which spares the walk over the ring.
pub(crate) fn in_water(water: &[(Bounds, &LandPolygon)], lat: f64, lon: f64) -> bool {
    water
        .iter()
        .any(|(bounds, polygon)| in_area(bounds, polygon, lat, lon))
}

/// Whether a position lies in one area, given the box around its outer ring.
fn in_area(bounds: &Bounds, polygon: &LandPolygon, lat: f64, lon: f64) -> bool {
    let (lat0, lat1, lon0, lon1) = *bounds;
    (lat0..=lat1).contains(&lat)
        && (lon0..=lon1).contains(&lon)
        && ring_contains(&polygon.outer, (lat, lon))
        && !polygon
            .holes
            .iter()
            .any(|hole| ring_contains(hole, (lat, lon)))
}

/// A test "is this point of the map in water" with the rule of `road_in_water` (the areas of
/// `WATER_PRIORITY` (3), their holes left out), for the smoothing of the road lines. The areas are turned into map
/// metres once, so the test can be shared between threads, which a [`MapGeo`] cannot. A ring that cannot be
/// projected is left out.
pub fn water_test(
    water: &[LandPolygon],
    frame: &MapGeo,
) -> impl Fn((f64, f64)) -> bool + Sync + use<> {
    let to_map = |ring: &[(f64, f64)]| -> Option<Vec<(f64, f64)>> {
        ring.iter()
            .map(|&(lat, lon)| frame.to_map(lat, lon).ok())
            .collect()
    };
    // the "lat" of a position is its x and the "lon" its y: the ring walk does not care
    let areas: Vec<(Bounds, LandPolygon)> = water
        .iter()
        .filter(|p| p.priority == WATER_PRIORITY)
        .filter_map(|p| {
            let outer = to_map(&p.outer)?;
            let holes = p.holes.iter().filter_map(|h| to_map(h)).collect();
            let area = LandPolygon {
                class: p.class,
                priority: p.priority,
                outer,
                holes,
            };
            Some((outer_bounds(&area), area))
        })
        .collect();
    move |(x, y)| {
        areas
            .iter()
            .any(|(bounds, polygon)| in_area(bounds, polygon, x, y))
    }
}

/// The road pieces that stand in water (bridges may).
fn water_violations(net: &PlacedNetwork, water: &[LandPolygon], frame: &MapGeo) -> Vec<Violation> {
    let lakes: Vec<_> = water
        .iter()
        .filter(|p| p.priority == WATER_PRIORITY)
        .map(|p| (outer_bounds(p), p))
        .collect();
    if lakes.is_empty() {
        return Vec::new();
    }
    net.roads
        .iter()
        .filter(|road| road.kind != PlacedKind::Bridge)
        .filter_map(|road| {
            let at = (road.origin.x, road.origin.y);
            let (lat, lon) = frame.to_geo(at.0, at.1).ok()?;
            in_water(&lakes, lat, lon).then(|| {
                violation(
                    Rule::RoadInWater,
                    at,
                    format!("Road {} stands in water", road.slot.stretch),
                )
            })
        })
        .collect()
}

/// The places where the earthworks hit the cap, once per square of 50 m.
fn capped_violations(capped: &[(f64, f64)]) -> Vec<Violation> {
    let mut regions: BTreeMap<(i64, i64), (f64, f64)> = BTreeMap::new();
    for &(x, y) in capped {
        #[expect(
            clippy::cast_possible_truncation,
            reason = "a region number of a map position"
        )]
        let key = ((x / REGION_M).floor() as i64, (y / REGION_M).floor() as i64);
        regions.entry(key).or_insert((x, y));
    }
    regions
        .into_values()
        .map(|at| {
            violation(
                Rule::EarthworksCapped,
                at,
                "The earthworks stop at 60 m and leave a step: a steep slope meets the road here"
                    .to_string(),
            )
        })
        .collect()
}

/// One finding for each junction piece the placement refused because the roads do not meet it square, at its
/// crossing, naming the piece, the roads and both angles (see [`crate::roadnet::JunctionAngles`]).
fn refused_violations(refused: &[JunctionRefused]) -> Vec<Violation> {
    refused
        .iter()
        .map(|r| violation(Rule::JunctionAngleOverlaid, r.at, refused_message(r)))
        .collect()
}

/// What [`JunctionAngleOverlaid`](Rule::JunctionAngleOverlaid) says about one refused piece: the piece, the roads
/// and the two angles with the limits they missed, as one side arm reads and as several do.
fn refused_message(refused: &JunctionRefused) -> String {
    let model = &refused.model;
    let through = &refused.through;
    let sides = and_list(&refused.sides);
    let measured: Vec<String> = refused
        .angles
        .arm_deg
        .iter()
        .map(|d| format!("{d:.1}"))
        .collect();
    let (verb, leaves) = if refused.sides.len() == 1 && measured.len() == 1 {
        ("meets", "it leaves")
    } else {
        ("cross", "they leave")
    };
    let arms = and_list(&measured);
    let bend = refused.angles.bend_deg;
    format!(
        "No junction piece ({model}) where {sides} {verb} {through}: {leaves} at {arms} degrees \
         (a piece fits {T_ARM_MIN_DEG:.0} to {T_ARM_MAX_DEG:.0}) and the through road bends by {bend:.1} \
         degrees (a piece fits less than {T_THROUGH_BEND_MAX_DEG:.0}). The roads are overlaid."
    )
}

/// The items as a list in words: `a`, `a and b`, `a, b and c`.
fn and_list(items: &[String]) -> String {
    match items.split_last() {
        None => String::new(),
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
    }
}

/// One violation for each link that is still over its ceiling after the height solve, at the middle of the two
/// junctions.
fn junction_violations(junctions: &Junctions) -> Vec<Violation> {
    junctions
        .unresolved
        .iter()
        .filter_map(|&i| junctions.links.get(i))
        .filter_map(|link| {
            let (a, b) = (junctions.points.get(link.a)?, junctions.points.get(link.b)?);
            Some(violation(
                Rule::JunctionTooSteep,
                (f64::midpoint(a.at.0, b.at.0), f64::midpoint(a.at.1, b.at.1)),
                format!(
                    "Junctions too close for their heights: {:.1} m over {:.0} m",
                    (a.height_at(link.a_at) - b.height_at(link.b_at)).abs(),
                    link.length
                ),
            ))
        })
        .collect()
}

/// A piece planned further from the original ground than [`earthwork_allowance_m`] allows for its side
/// slope, at its middle; a piece without ground data (NaN) is not reported.
fn far_from_ground(piece: &PieceCheck) -> Option<Violation> {
    let allowance = earthwork_allowance_m(piece.side_slope);
    if piece.off_ground_m.is_nan() || piece.off_ground_m.abs() <= allowance {
        return None;
    }
    let message = if piece.off_ground_m < 0.0 {
        format!(
            "Cut {:.1} m deep; {allowance:.0} m fit this ground",
            -piece.off_ground_m
        )
    } else {
        format!(
            "Embankment {:.1} m high; {allowance:.0} m fit this ground",
            piece.off_ground_m
        )
    };
    let at = (
        f64::midpoint(piece.start.0, piece.end.0),
        f64::midpoint(piece.start.1, piece.end.1),
    );
    Some(violation(Rule::RoadFarFromGround, at, message))
}

/// One violation for each part of a road left out because another road runs along it, in the middle of it.
fn duplicate_violations(duplicates: &[DroppedDuplicate]) -> Vec<Violation> {
    duplicates
        .iter()
        .map(|d| {
            violation(
                Rule::RoadDuplicateDropped,
                d.at,
                format!(
                    "Road {} runs along {} for {:.0} m: OpenStreetMap draws it twice, this part is not placed",
                    d.stretch,
                    d.kept,
                    d.to_m - d.from_m
                ),
            )
        })
        .collect()
}

/// One violation for each short tunnel that became an underpass (`tunnel_made_underpass`), where it crosses under
/// the bridge: the place of the crossing, which does not depend on which stretch the pieces of the road below ended
/// up in (a stretch shorter than a piece is covered by pieces of the stretches it continues). None for an underpass
/// that was then levelled into a crossing with its bridge: it no longer passes below it (`bridge_levelled` says so).
fn underpass_violations(underpasses: &[Underpass], levelled: &[Levelled]) -> Vec<Violation> {
    underpasses
        .iter()
        .filter(|u| {
            !levelled
                .iter()
                .any(|l| l.bridge == u.bridge && l.road == u.stretch)
        })
        .map(|u| {
            let (stretch, bridge) = (&u.stretch, &u.bridge);
            violation(
                Rule::TunnelMadeUnderpass,
                u.at,
                format!(
                    "The tunnel {stretch} is short and passes under the bridge {bridge}: it is built as an underpass below it"
                ),
            )
        })
        .collect()
}

/// One violation for each bridge that became level road with a road it crossed (`bridge_levelled`), at the crossing -
/// the place is the one the levelling cut both roads at, so it does not depend on the pieces either road ended up in -
/// and one for each ramp that the crossing made unnecessary (`ramp_dropped`), at the middle of the ramp; then the
/// culverts ([`culvert_violations`]).
fn levelled_violations(net: &PlacedNetwork) -> Vec<Violation> {
    let (levelled, ramps) = (&net.levelled, &net.ramps);
    let mut out: Vec<Violation> = levelled
        .iter()
        .map(|l| {
            violation(
                Rule::BridgeLevelled,
                l.at,
                format!(
                    "Bridge {} stood {:.1} m above the road {} below it: the two meet in a level crossing",
                    l.bridge, l.height_m, l.road
                ),
            )
        })
        .collect();
    out.extend(ramps.iter().map(|r| {
        violation(
            Rule::RampDropped,
            r.at,
            format!(
                "The ramp {} between {} and {} is not needed at the level crossing: dropped",
                r.ramp, r.bridge, r.road
            ),
        )
    }));
    out.extend(culvert_report(net, None));
    out
}

/// The `bridge_culverted` violations of `net` as they read once the pipes of the build are placed: `pipes` are those of
/// [`crate::culvert::pipe_objects`], which leaves out a pipe the finished road would bury. They replace the ones
/// [`check_roads`] made from the plan. The water of some goes through the `rows` of [`crate::water::pipes`] instead.
#[must_use]
pub fn culvert_violations(
    net: &PlacedNetwork,
    pipes: &[PlacedPipe],
    rows: &[PipeRow],
) -> Vec<Violation> {
    culvert_report(
        net,
        Some(&|names| {
            let own = pipes.iter().filter(|pipe| {
                let id = pipe.object.id.as_ref();
                id.is_some_and(|id| names.contains(id.feature.as_str()))
            });
            let led = rows
                .iter()
                .filter(|row| row.serves.iter().any(|c| names.contains(c.line.as_str())))
                .flat_map(|row| &row.pipes);
            own.chain(led).fold((0, 1.0), |(count, scale), pipe| {
                (count + 1, pipe.object.scale.min(scale))
            })
        }),
    )
}

/// Takes the `water_crossing_closed` findings out of `told` whose water the pipes of `rows` lead through after all: they come
/// from the heights before the pipes are laid, and a row that begins lower or sags needs less room. One stays where a water
/// of the crossing is among `left`, without a pipe.
pub fn drop_piped(told: &mut Vec<Violation>, rows: &[PipeRow], left: &[Left]) {
    let piped = |at: (f64, f64)| {
        rows.iter().flat_map(|row| &row.serves).any(|c| c.at == at)
            && !left.iter().any(|l| l.crossing.at == at)
    };
    told.retain(|v| v.rule != Rule::WaterCrossingClosed || !piped(v.at));
}

/// The `water_crossing_closed` findings of the crossings among `left`, whose water goes on neither in the open nor through a
/// pipe. What is among the findings `told` already is not told again, and a bridge is told as `river_closed`.
#[must_use]
pub fn unlaid_violations(left: &[Left], told: &[Violation]) -> Vec<Violation> {
    left.iter()
        .filter(|l| l.crossing.kind == CrossingKind::Culvert)
        .filter(|l| {
            let mut same = told.iter().filter(|v| v.rule == Rule::WaterCrossingClosed);
            !same.any(|v| v.at == l.crossing.at)
        })
        .map(|l| {
            let what = if l.crossing.rail { "railway" } else { "road" };
            let why = match l.why {
                Unlaid::Room(missing_m) => format!(
                    "no pipe fits under it from bed to bed, {missing_m:.1} m of height are missing"
                ),
                Unlaid::Buried => {
                    "a pipe low enough to fit under it would end in the ground on its upper side"
                        .to_owned()
                }
                Unlaid::NoBed => "the water has no bed there that a pipe could lie on".to_owned(),
            };
            Violation {
                rule: Rule::WaterCrossingClosed,
                message: format!("The {what} {} closes {}: {why}", l.crossing.line, l.reach),
                at: l.crossing.at,
            }
        })
        .collect()
}

/// How many pipes were laid for the bridge with the stretches of these names, and the smallest scale of them.
type LaidPipes<'a> = &'a dyn Fn(&BTreeSet<&str>) -> (usize, f64);

/// One violation for each bridge built as a fill with culvert pipes (`bridge_culverted`), at its first crossing: the
/// bridge, the water it crossed (by kind), how high its line stood above it (the highest of its crossings) and how
/// many pipes were laid (`laid`; `None`: as planned); a fill whose pipes would all lie buried says so, at the bridge's middle, or at the crossing where only the build saw it.
fn culvert_report(net: &PlacedNetwork, laid: Option<LaidPipes<'_>>) -> Vec<Violation> {
    net.bridge_fits
        .iter()
        .filter_map(|f| {
            let BridgeKind::Culvert { crossings, .. } = &f.kind else {
                return None;
            };
            let Some(first) = crossings.first() else {
                // every pipe would have lain buried: the road crosses the stream on the ground
                return Some(violation(
                    Rule::BridgeCulverted,
                    f.at,
                    format!(
                        "Bridge {} stood too low above the stream for a pipe to show: built as a fill, the road crosses the stream on the ground without a pipe",
                        f.stretches.join("+"),
                    ),
                ));
            };
            let height = crossings.iter().map(|c| c.height).fold(0.0, f64::max);
            let (pipes, scale) = laid.map_or_else(
                || {
                    let count = crossings.iter().map(|c| c.count).sum();
                    (count, crossings.iter().map(|c| c.scale).fold(1.0, f64::min))
                },
                // a pipe is named after the bridge, or after the stretch of it that the water crosses
                |laid| {
                    let names: BTreeSet<&str> = f
                        .stretches
                        .iter()
                        .chain([&f.stretch])
                        .map(String::as_str)
                        .collect();
                    laid(&names)
                },
            );
            let water: Vec<&str> = crossings.iter().map(|c| c.kind.name()).collect();
            if pipes == 0 {
                return Some(violation(
                    Rule::BridgeCulverted,
                    first.at,
                    format!(
                        "Bridge {} stood {height:.1} m above the {}: built as a fill; the road as built lies too low over the stream for a pipe to show, so no pipe is laid",
                        f.stretches.join("+"),
                        water.join(" and "),
                    ),
                ));
            }
            let scaled = if scale < 1.0 - 1e-9 {
                format!(" at scale {scale:.2}")
            } else {
                String::new()
            };
            Some(violation(
                Rule::BridgeCulverted,
                first.at,
                format!(
                    "Bridge {} stood {:.1} m above the {}: built as a fill with {} culvert {}{}",
                    f.stretches.join("+"),
                    height,
                    water.join(" and "),
                    pipes,
                    if pipes == 1 { "pipe" } else { "pipes" },
                    scaled,
                ),
            ))
        })
        .collect()
}

/// One violation for each curve the smoothing widened (`road_curve_widened`) and one for each curve that could
/// not be built as a curve (`road_curve_too_tight`), at the tightest point of the curve.
fn smooth_violations(smooth: Option<&SmoothReport>) -> Vec<Violation> {
    let Some(smooth) = smooth else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for z in &smooth.zones {
        let road = z.stretches.join(", ");
        if z.blocked_by_water {
            out.push(violation(
                Rule::RoadCurveTooTight,
                z.at,
                format!(
                    "The curve of {road} was left as drawn: widening it would put the road in water (radius {:.1} m, {:.1} m wanted)",
                    z.radius_before_m, z.radius_wanted_m
                ),
            ));
        } else if z.plate_candidate {
            out.push(violation(
                Rule::RoadCurveTooTight,
                z.at,
                format!(
                    "The curve of {road} cannot be built as a curve: radius {:.1} m reached, {:.1} m wanted",
                    z.radius_after_m, z.radius_wanted_m
                ),
            ));
        } else if z.max_outward_m > 0.0 || z.max_inward_m > 0.0 {
            out.push(violation(
                Rule::RoadCurveWidened,
                z.at,
                format!(
                    "The curve of {road} was widened: radius {:.1} m -> {:.1} m, moved by up to {:.1} m",
                    z.radius_before_m,
                    z.radius_after_m,
                    z.max_outward_m.max(z.max_inward_m)
                ),
            ));
        }
    }
    out
}

/// One violation for each curve road planning re-routed (`road_curve_planned`, at the tightest point of the zone,
/// with the radius before and after, the largest move and, when a relaxation was needed, how much steeper than
/// drawn it is) and one for each curve it left as drawn (`road_curve_not_planned`, with the reason and the radius
/// the curve has). `None` (the stage is off) has none.
#[must_use]
pub fn reroute_violations(reroute: Option<&RerouteReport>) -> Vec<Violation> {
    let Some(report) = reroute else {
        return Vec::new();
    };
    report
        .zones
        .iter()
        .map(|z| {
            let road = z.stretches.join(", ");
            match &z.outcome {
                ZoneOutcome::Planned => {
                    // the drawn grade is the mean rise and the planned one the steepest profile step, over
                    // the whole zone: a route found at a raised limit can still be under its drawn mean
                    // (the relaxation may have been for a different leg, or only the budget ran out), so
                    // the figure is cut at zero rather than printed negative
                    let steeper = if z.relax_steps > 0 {
                        format!(
                            ", {:.1} points steeper than drawn",
                            ((z.planned_grade - z.drawn_grade) * 100.0).max(0.0)
                        )
                    } else {
                        String::new()
                    };
                    violation(
                        Rule::RoadCurvePlanned,
                        z.at,
                        format!(
                            "The curve of {road} was planned: radius {:.1} m -> {:.1} m, the route strays up to \
                             {:.1} m from the drawn line{steeper}",
                            z.radius_before_m, z.radius_after_m, z.max_stray_m
                        ),
                    )
                }
                ZoneOutcome::Kept { reason, detail } => {
                    // `radius_after_m` covers only the legs that were planned; a kept leg's drawn
                    // tightness is in `radius_before_m` (a zone with no planned leg has the same
                    // value in both, but the drawn one is used regardless, so a partly planned zone
                    // cannot hide a kept bend behind its planned legs' radius)
                    let drawn_kept = z.max_stray_m <= 0.0;
                    let radius = if drawn_kept {
                        z.radius_before_m
                    } else {
                        // part of the zone moved: the tightest radius it keeps is the smaller of
                        // the drawn and the planned ones
                        z.radius_before_m.min(z.radius_after_m)
                    };
                    let what = if drawn_kept {
                        "keeps its drawn line"
                    } else {
                        "is partly planned"
                    };
                    violation(
                        Rule::RoadCurveNotPlanned,
                        z.at,
                        format!(
                            "The curve of {road} {what}: {}, {detail}; radius {:.1} m, {:.1} m wanted",
                            reason.id(),
                            radius,
                            z.radius_wanted_m
                        ),
                    )
                }
            }
        })
        .collect()
}

/// The findings of the island step: one for each island collapsed and one for each left as drawn.
fn island_violations(clean: &CleanReport) -> Vec<Violation> {
    let mut out = Vec::new();
    out.extend(clean.islands.iter().map(|i| {
        let by = i.moved.iter().map(|m| m.by_m).fold(0.0_f64, f64::max);
        violation(
            Rule::RoadIslandCollapsed,
            i.at,
            format!(
                "The roads around an island of {:.0} m2 are one junction with {} arms: {} are not placed, the \
                 largest move of a junction is {:.1} m",
                i.area_m2,
                i.arms,
                i.dropped.join(", "),
                by
            ),
        )
    }));
    out.extend(clean.islands_kept.iter().map(|k| {
        violation(
            Rule::RoadIslandKept,
            k.at,
            format!(
                "The roads {} around an island were left as they are: {}",
                k.stretches.join(", "),
                k.reason
            ),
        )
    }));
    out
}

/// The findings of the bypass step: one for each loop dropped and one for each left as drawn.
fn bypass_violations(clean: &CleanReport) -> Vec<Violation> {
    let mut out = Vec::new();
    out.extend(clean.bypasses.iter().map(|d| {
        violation(
            Rule::RoadBypassDropped,
            d.at,
            format!(
                "Road {} ({:.0} m) leaves {} and comes back to it {:.0} m further on with nothing else on it: it is \
                 not placed",
                d.dropped.join(", "),
                d.length_m,
                d.road,
                d.way_m
            ),
        )
    }));
    out.extend(clean.bypasses_kept.iter().map(|k| {
        violation(
            Rule::RoadBypassKept,
            k.at,
            format!(
                "The loop {} beside {} was left as it is: {}",
                k.stretches.join(", "),
                k.road,
                k.reason
            ),
        )
    }));
    out
}

/// The findings of the carriageway step: one for each pair merged and one for each pair left as drawn.
fn carriageway_violations(clean: &CleanReport) -> Vec<Violation> {
    let mut out = Vec::new();
    out.extend(clean.carriageways.iter().map(|m| {
        violation(
            Rule::RoadCarriagewaysMerged,
            m.at,
            format!(
                "The roads {} and {} are the two carriageways of one road: for {:.0} m they are one road in the \
                 middle ({}), the largest move is {:.1} m{}",
                m.a.join(", "),
                m.b.join(", "),
                m.run_m,
                m.into.join(", "),
                m.moved_m,
                if m.dropped.is_empty() {
                    String::new()
                } else {
                    format!(
                        "; the piece of a cross road between them ({}) is gone",
                        m.dropped.join(", ")
                    )
                }
            ),
        )
    }));
    out.extend(clean.carriageways_kept.iter().map(|k| {
        violation(
            Rule::RoadCarriagewaysKept,
            k.at,
            format!(
                "The roads {} and {} are the two carriageways of one road and disturb each other; they were left \
                 as they are: {}",
                k.a.join(", "),
                k.b.join(", "),
                k.reason
            ),
        )
    }));
    out
}

/// The findings of the square-join step: one for each side road bent to meet its through road square and one for
/// each left as drawn. (The angle is spelled out in words so that the first measure of the message, which the
/// in-game check ranks by, is the distance the node moved.)
fn square_violations(clean: &CleanReport) -> Vec<Violation> {
    let mut out = Vec::new();
    out.extend(clean.squared.iter().map(|j| {
        violation(
            Rule::RoadJoinSquared,
            j.at,
            format!(
                "The road {} met {} at {:.0} degrees: its end is bent to meet it square, the junction moved {:.1} m",
                j.stretch, j.onto, j.angle_deg, j.shift_m
            ),
        )
    }));
    out.extend(clean.not_squared.iter().map(|k| {
        violation(
            Rule::RoadJoinNotSquared,
            k.at,
            format!(
                "The road {} meets another at {:.0} degrees and was left as it is: {}",
                k.stretch, k.angle_deg, k.reason
            ),
        )
    }));
    out
}

/// The finding for a roundabout or a turning loop that [`crate::roadnet::collapse_small_rings`] left out.
fn collapsed_ring(r: &crate::roadnet::Ring) -> Violation {
    if r.roundabout {
        violation(
            Rule::RoadRoundaboutCollapsed,
            r.centre,
            format!(
                "A roundabout of {:.1} m radius is too small: it is a plain junction",
                r.radius
            ),
        )
    } else {
        violation(
            Rule::RoadLoopCollapsed,
            r.centre,
            format!(
                "A turning loop of {:.1} m radius is too small: the road runs on to its centre and ends there",
                r.radius
            ),
        )
    }
}

/// One violation for each change the clean-up of the graph made, at the place of the change. Nothing is changed
/// silently. A junction on the end of a bridge that is plain road is no finding: such a bridge has no part whose
/// end a junction could sit on, and the junction there is what levelling and filling make on purpose (see
/// [`plain_road_bridges`]).
fn clean_violations(clean: &CleanReport, net: &PlacedNetwork) -> Vec<Violation> {
    let plain = plain_road_bridges(net);
    let mut out = Vec::new();
    out.extend(clean.roundabouts.iter().map(collapsed_ring));
    out.extend(clean.sidepaths.iter().map(|d| {
        violation(
            Rule::RoadSidepathDropped,
            d.at,
            format!(
                "Road {} runs beside {} for {:.0} m: this part is not placed",
                d.stretch,
                d.road,
                d.to_m - d.from_m
            ),
        )
    }));
    out.extend(clean.stubs.iter().map(|d| {
        violation(
            Rule::RoadStubDropped,
            d.at,
            format!(
                "Road {} is a dead end of {:.1} m: it is not placed",
                d.stretch, d.length_m
            ),
        )
    }));
    out.extend(carriageway_violations(clean));
    out.extend(island_violations(clean));
    out.extend(bypass_violations(clean));
    out.extend(square_violations(clean));
    out.extend(clean.merged.iter().map(|m| {
        violation(
            Rule::RoadJunctionsMerged,
            m.at,
            format!(
                "The junctions {:?} are close to {}: they are one junction",
                m.merged, m.kept
            ),
        )
    }));
    out.extend(clean.not_merged.iter().map(|n| {
        violation(
            Rule::RoadJunctionsNotMerged,
            n.at,
            format!(
                "The junctions {:?} are close together but were left as they are: {}",
                n.nodes, n.reason
            ),
        )
    }));
    out.extend(clean.approaches.iter().map(|a| {
        let what = match a.kind {
            ApproachKind::SideRoadsMoved => {
                format!("{} road(s) were joined further along", a.moved.len())
            }
            ApproachKind::BridgeShortened => "the bridge was shortened".to_string(),
        };
        violation(
            Rule::BridgeApproachMade,
            a.at,
            format!(
                "A junction was moved off the end {} of bridge {}: {what}",
                a.end, a.bridge
            ),
        )
    }));
    out.extend(
        clean
            .no_approach
            .iter()
            .filter(|n| !plain.contains(n.bridge.as_str()))
            .map(|n| {
                violation(
                    Rule::BridgeEndAtJunction,
                    n.at,
                    format!(
                        "A junction sits on the end {} of bridge {} and could not be moved off it: {}",
                        n.end, n.bridge, n.reason
                    ),
                )
            }),
    );
    out
}

/// The stretches of the bridges that are plain road: no part at all, so no end of a part could be moved off a
/// junction there — a junction on their end is what levelling a crossing and filling a bridge make on purpose (see
/// [`crate::roadnet::level_low_crossings`] and [`crate::bridgekind::BridgeKind::Embankment`]).
fn plain_road_bridges(net: &PlacedNetwork) -> BTreeSet<&str> {
    net.bridge_fits
        .iter()
        .filter(|f| {
            matches!(
                f.kind,
                BridgeKind::Fill | BridgeKind::Embankment | BridgeKind::Culvert { .. }
            )
        })
        .flat_map(|f| f.stretches.iter().map(String::as_str))
        .collect()
}

/// An OpenStreetMap bridge that the install has no part for: one violation in its middle.
fn not_built_violations(net: &PlacedNetwork) -> Vec<Violation> {
    net.bridge_fits
        .iter()
        .filter(|f| f.fallback.contains(&Fallback::NoParts))
        .map(|f| {
            violation(
                Rule::BridgeNotBuilt,
                f.at,
                format!(
                    "Bridge {} ({:.0} m) is plain road: the install has no concrete panels and no bridge model that fits it",
                    f.stretch, f.length
                ),
            )
        })
        .collect()
}

/// Less than this of a road's interval missing is no finding (rounding of the model's measured geometry), in metres.
const BLOCKS_MIN_M: f64 = 0.05;

/// A bridge whose part stands on a road below it, or ends on it: one violation for each road, in the order of the
/// bridges and their roads, with the metres of the road's interval that are missing. A road that was not placed
/// under the bridge is none (see [`crate::bridgefit::BelowFit::placed`]).
fn blocks_violations(net: &PlacedNetwork) -> Vec<Violation> {
    net.bridge_fits
        .iter()
        .flat_map(|f| f.below.iter().map(move |b| (f, b)))
        .filter(|(_, b)| b.placed && b.missing > BLOCKS_MIN_M)
        .map(|(f, b)| {
            violation(
                Rule::BridgeBlocksRoad,
                b.at,
                format!(
                    "Bridge {} lies on the road {} below it: {:.1} m of the {:.1} m the road needs are under a solid part or past the end of the deck",
                    f.stretch,
                    b.lower,
                    b.missing,
                    b.interval.1 - b.interval.0
                ),
            )
        })
        .collect()
}

/// Bridges with ground left above the underside of their deck: one violation for each, where the ground is highest
/// above it, naming what holds it.
fn buried_violations(
    buried: &[Buried],
    net: &PlacedNetwork,
    profiles: &Profiles,
) -> Vec<Violation> {
    buried
        .iter()
        .map(|b| {
            let holder = match b.holder {
                Holder::Patch(at) => {
                    format!("a level patch at ({:.0}, {:.0})", at.0, at.1)
                }
                Holder::None => "no road (the ground was not cut there)".to_string(),
                Holder::Strip(i) => {
                    let ids = profiles
                        .strips
                        .get(i)
                        .map(|strip| nearest_stretches(net, strip, b.at))
                        .unwrap_or_default();
                    // the build also shapes the ground with strips of railway beds and of the ground between a bed
                    // and a road, which come after the roads' own and name no road
                    if ids.is_empty() {
                        "the bed of a railway or the ground shaped beside it".to_string()
                    } else {
                        format!("the road {}", ids.join(", "))
                    }
                }
            };
            let reference = if b.guarded {
                "the deck"
            } else {
                "the underside of its deck"
            };
            violation(
                Rule::BridgeBuried,
                b.at,
                format!(
                    "The ground under bridge {} is {:.1} m above {reference} at {} {}, held by {holder}",
                    b.stretch,
                    b.above_m,
                    b.vertices,
                    if b.vertices == 1 { "place" } else { "places" }
                ),
            )
        })
        .collect()
}

/// The up to three stretch ids of the roads of `strip` whose placed road comes nearest to `at`, nearest first and
/// each once: a strip runs over a whole chain, most of whose roads are nowhere near the place it is named for.
fn nearest_stretches<'a>(
    net: &'a PlacedNetwork,
    strip: &crate::profile::RoadStrip,
    at: (f64, f64),
) -> Vec<&'a str> {
    let mut roads: Vec<(f64, &'a str)> = strip
        .slots
        .iter()
        .filter_map(|slot| net.roads.get(*slot))
        .map(|road| {
            let distance =
                segment_distance(at, (road.start.x, road.start.y), (road.end.x, road.end.y));
            (distance, road.slot.stretch.as_str())
        })
        .collect();
    roads.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut ids: Vec<&'a str> = Vec::new();
    for (_, id) in roads {
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    ids.truncate(3);
    ids
}

/// The stretch ids of a road of the network, junction pieces' `a|b` ids split.
fn stretch_parts(net: &PlacedNetwork, slot: usize) -> impl Iterator<Item = &str> {
    net.roads
        .get(slot)
        .into_iter()
        .flat_map(|r| r.slot.stretch.split('|'))
}

/// Where a strip passes closest to `target` on its way out from joint `from`, heading `forward` (towards higher
/// joint indices) or back, up to `reach` metres of strip: the point and the strip's height there.
fn strip_near(
    strip: &crate::profile::RoadStrip,
    from: usize,
    forward: bool,
    target: (f64, f64),
    reach: f64,
) -> Option<((f64, f64), f64)> {
    let mut best: Option<(f64, (f64, f64), f64)> = None;
    let mut walked = 0.0;
    let mut here = *strip.joints.get(from)?;
    let mut index = from;
    while walked <= reach {
        let stepped = if forward {
            index.checked_add(1)
        } else {
            index.checked_sub(1)
        };
        let Some((next_index, next)) =
            stepped.and_then(|i| strip.joints.get(i).map(|joint| (i, *joint)))
        else {
            break;
        };
        index = next_index;
        let (dx, dy) = (next.0 - here.0, next.1 - here.1);
        let len2 = dx * dx + dy * dy;
        let t = if len2 > 0.0 {
            (((target.0 - here.0) * dx + (target.1 - here.1) * dy) / len2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let point = (here.0 + dx * t, here.1 + dy * t);
        let height = here.2 + (next.2 - here.2) * t;
        let d = (point.0 - target.0).hypot(point.1 - target.1);
        if best.is_none_or(|(b, _, _)| d < b) {
            best = Some((d, point, height));
        }
        walked += len2.sqrt();
        here = next;
    }
    best.map(|(_, point, height)| (point, height))
}

/// Where a strip first enters the circle `(centre, radius)` on its way out from joint `from`, heading `forward` or
/// back, within [`RAMP_JOINT_MIN_M`] of strip: the point, the strip's height there and how far along the strip it
/// is from joint `from`. `None` where it does not (or if joint `from` is already inside).
fn strip_enter(
    strip: &crate::profile::RoadStrip,
    from: usize,
    forward: bool,
    (centre, radius): ((f64, f64), f64),
) -> Option<((f64, f64), f64, f64)> {
    let mut walked = 0.0;
    let mut here = *strip.joints.get(from)?;
    let mut index = from;
    while walked < RAMP_JOINT_MIN_M {
        let stepped = if forward {
            index.checked_add(1)
        } else {
            index.checked_sub(1)
        };
        let (next_index, next) =
            stepped.and_then(|i| strip.joints.get(i).map(|joint| (i, *joint)))?;
        index = next_index;
        let (dx, dy) = (next.0 - here.0, next.1 - here.1);
        let qa = dx * dx + dy * dy;
        if qa > 0.0 {
            let (fx, fy) = (here.0 - centre.0, here.1 - centre.1);
            let qb = 2.0 * (fx * dx + fy * dy);
            let discriminant = qb * qb - 4.0 * qa * (fx * fx + fy * fy - radius * radius);
            if discriminant > 0.0 {
                let t = (-qb - discriminant.sqrt()) / (2.0 * qa);
                // a tolerance, as a joint may lie on the circle's edge
                if (-1e-9..=1.0 + 1e-9).contains(&t) {
                    let height = here.2 + (next.2 - here.2) * t;
                    return Some((
                        (here.0 + dx * t, here.1 + dy * t),
                        height,
                        walked + t * qa.sqrt(),
                    ));
                }
            }
        }
        walked += qa.sqrt();
        here = next;
    }
    None
}

/// What a deck's end joins, as the step to it (its height less the deck's, see [`EndStep::step`]): the junction
/// it belongs to within its reach, or the end of another road within [`END_JOIN_M`]. The one with the largest
/// step, if any has a finite height.
fn end_neighbour(
    net: &PlacedNetwork,
    profiles: &Profiles,
    junctions: &Junctions,
    own: (usize, usize, bool, bool),
    ports: ((f64, f64), (f64, f64)),
    deck: f64,
    ids: &[&str],
) -> Option<(f64, String, bool)> {
    let (port, other_port) = ports;
    let (chain_end, forward) = (own.2, own.3);
    let mut found: Vec<(f64, String, bool)> = Vec::new();
    // the junctions that belong to the bridge, with their distance from this end and from the deck's other end
    let named: Vec<(&crate::junctions::Junction, f64, f64)> = junctions
        .points
        .iter()
        .filter(|j| ids.iter().any(|id| j.stretches.contains(*id)))
        .map(|j| {
            (
                j,
                (j.at.0 - port.0).hypot(j.at.1 - port.1),
                (j.at.0 - other_port.0).hypot(j.at.1 - other_port.1),
            )
        })
        .collect();
    // The nearest one within its patch and, for the end of a chain, the reach of the end rule: what the height
    // solve holds the deck to (a deck inside a chain is held only within the patch). Beyond the patch it must
    // also be nearer this end than the deck's other end.
    let junction = named
        .iter()
        .filter(|(j, d, other)| {
            *d <= j.patch_m || (chain_end && *d <= j.patch_m + HOLD_M && *d < *other)
        })
        .min_by(|a, b| a.1.total_cmp(&b.1));
    if let Some((j, _, _)) = junction {
        let under = j.kind == JunctionKind::Overlay && ids.iter().any(|id| j.lower.contains(*id));
        let height = j.height_at(port) - if under { OVERLAY_DROP_M } else { 0.0 };
        found.push((
            height - deck,
            format!("junction at ({:.0}, {:.0})", j.at.0, j.at.1),
            false,
        ));
    }
    if !chain_end {
        // A deck inside a chain is not held to a junction beyond its patch, but the strip may run through the
        // junction's patch there: the height solve holds it to the junction's plane (a crossing row) and may give
        // that up where keeping it costs more than the break (the vertical-bend rows next to the level deck). Compare the strip with the junction's plane where it passes
        // closest to the junction, inside the patch, for every junction of the bridge's roads within
        // [`CROSSING_REACH_M`] of the patch and nearer this end than the deck's other end.
        for (j, d, _) in named.iter().filter(|(j, d, other)| {
            *d > j.patch_m && *d <= j.patch_m + CROSSING_REACH_M && *d < *other
        }) {
            // where the height solve ties the strip to the plane: where it enters the patch if that is within
            // `RAMP_JOINT_MIN_M` of the deck's end (no joint fits there), else where it passes nearest
            let reached = profiles.strips.get(own.0).and_then(|strip| {
                strip_enter(strip, own.1, forward, (j.at, j.patch_m))
                    .filter(|(_, _, walked)| *walked < RAMP_JOINT_MIN_M)
                    .map(|(point, height, _)| (point, height))
                    .or_else(|| strip_near(strip, own.1, forward, j.at, d + j.patch_m))
                    .filter(|(point, _)| (point.0 - j.at.0).hypot(point.1 - j.at.1) <= j.patch_m)
            });
            let Some((point, strip_height)) = reached else {
                continue;
            };
            let under =
                j.kind == JunctionKind::Overlay && ids.iter().any(|id| j.lower.contains(*id));
            let height = j.height_at(point) - if under { OVERLAY_DROP_M } else { 0.0 };
            found.push((
                height - strip_height,
                format!("junction at ({:.0}, {:.0})", j.at.0, j.at.1),
                true,
            ));
        }
    }
    // a road that ends at the deck's end (another road, or the other end of the bridge's own road)
    for (index, strip) in profiles.strips.iter().enumerate() {
        let last = strip.joints.len().saturating_sub(1);
        for joint in [0, last] {
            if index == own.0 && joint == own.1 {
                continue;
            }
            let Some(at) = strip.joints.get(joint) else {
                continue;
            };
            if (at.0 - port.0).hypot(at.1 - port.1) <= END_JOIN_M {
                let id = strip
                    .slots
                    .first()
                    .and_then(|s| stretch_parts(net, *s).next())
                    .unwrap_or("?");
                found.push((at.2 - deck, format!("road {id}"), false));
            }
        }
    }
    found
        .into_iter()
        .filter(|(step, _, _)| step.is_finite())
        .max_by(|a, b| a.0.abs().total_cmp(&b.0.abs()))
}

/// The deck of a bridge at one end and what it joins there (see [`bridge_end_steps`]).
#[derive(Debug, Clone, PartialEq)]
pub struct EndStep {
    /// The id of the bridge stretch.
    pub stretch: String,
    /// Which end of the deck: 0 the first, 1 the last.
    pub end: usize,
    /// The end of the deck, in map metres.
    pub at: (f64, f64),
    /// The height of what it joins less the deck's height, in metres: positive where the deck is below it. For a deck
    /// inside a chain whose junction lies beyond the junction's patch, it is the junction's plane less the strip's
    /// height where the strip passes closest to the junction (inside the patch).
    pub step: f64,
    /// What it joins, for people.
    pub what: String,
    /// Whether the step is the road beyond the deck against the plane of a junction it runs through (the deck's end is
    /// not at that junction), not the deck against what it joins.
    pub crossing: bool,
}

/// Every end of a bridge's deck that joins a junction of the bridge's roads or the end of another road, with the
/// step to it (not only the ones over [`END_STEP_TOL_M`]).
///
/// A deck is level and one variable of the height solve. An end of it is compared with the junction of the
/// bridge's roads that the solve holds the deck to (within the junction's patch, and for the end of a chain also
/// [`HOLD_M`] beyond it if it is nearer this end than the deck's other end): the junction's plane (an overlay's lower
/// road is [`OVERLAY_DROP_M`] below it); or with a road that ends within 1.5 m of it. What is not joined
/// to the bridge is not compared. A deck inside a chain whose junction lies beyond the patch is not held to it,
/// but the strip beyond the deck may run through the patch (the height solve holds it to the junction's plane
/// there, and gives that up where keeping it costs more than the break, the vertical-bend rows next to the level
/// deck): then the strip's height where it passes closest to
/// the junction (inside the patch) is compared with the junction's plane there, for every junction of the bridge's
/// roads within [`CROSSING_REACH_M`] of the patch and nearer this end than the deck's other end (a break with a
/// junction farther than that beyond its patch is not compared); the plane is not
/// read beyond its patch at the deck's port (a ramp between the deck and the patch is `road_grade`'s).
/// Heights that are not numbers give nothing.
#[must_use]
pub fn bridge_end_steps(
    net: &PlacedNetwork,
    profiles: &Profiles,
    junctions: &Junctions,
) -> Vec<EndStep> {
    let mut out = Vec::new();
    for (index, strip) in profiles.strips.iter().enumerate() {
        let is_deck = |i: usize| strip.bridge.get(i).copied().unwrap_or(false);
        let segments = strip.joints.len().saturating_sub(1);
        let mut i = 0;
        while i < segments {
            if !is_deck(i) {
                i += 1;
                continue;
            }
            let first = i;
            while i < segments && is_deck(i) {
                i += 1;
            }
            // the deck runs from joint `first` to joint `i`
            let ids: Vec<&str> = (first..i)
                .filter_map(|k| strip.slots.get(k))
                .flat_map(|s| stretch_parts(net, *s))
                .collect();
            let name = ids.first().copied().unwrap_or("?");
            let (Some(start), Some(finish)) = (strip.joints.get(first), strip.joints.get(i)) else {
                continue;
            };
            for (end, joint, port, other) in [(0, first, start, finish), (1, i, finish, start)] {
                let chain_end = joint == 0 || joint + 1 == strip.joints.len();
                let at = (port.0, port.1);
                let ports = (at, (other.0, other.1));
                let Some((step, what, crossing)) = end_neighbour(
                    net,
                    profiles,
                    junctions,
                    (index, joint, chain_end, end == 1),
                    ports,
                    port.2,
                    &ids,
                ) else {
                    continue;
                };
                if step.is_finite() {
                    out.push(EndStep {
                        stretch: name.to_string(),
                        end,
                        at,
                        step,
                        what,
                        crossing,
                    });
                }
            }
        }
    }
    out
}

/// The rule a [`GradeExcess`] of this kind is reported as.
fn excess_rule(kind: GradeExcessKind) -> Rule {
    match kind {
        GradeExcessKind::Grade | GradeExcessKind::VerticalBend | GradeExcessKind::GradeBreak => {
            Rule::RoadGrade
        }
        GradeExcessKind::RailGrade => Rule::RailGrade,
        GradeExcessKind::RailGradeChange => Rule::RailGradeChange,
    }
}

/// The message of a [`GradeExcess`]: a grade over its ceiling, a bend sharper than the vertical radius allows, or
/// a break of the grade over what a vehicle takes in a ramp zone.
fn excess_message(e: &GradeExcess) -> String {
    match e.kind {
        GradeExcessKind::Grade => format!(
            "Grade {:.0} % exceeds the limit of {:.0} %",
            e.grade * 100.0,
            e.limit * 100.0
        ),
        // the change of grade per metre is 1 / radius
        GradeExcessKind::VerticalBend => format!(
            "Crest or dip too sharp: vertical radius {:.0} m, the minimum is {:.0} m",
            1.0 / e.grade,
            1.0 / e.limit
        ),
        GradeExcessKind::GradeBreak => format!(
            "The grade changes by {:.0} % at one point, the most a vehicle takes there is {:.0} %",
            e.grade * 100.0,
            e.limit * 100.0
        ),
        GradeExcessKind::RailGrade => format!(
            "The railway is {:.1} % steep, the limit is {:.1} %",
            e.grade.abs() * 100.0,
            e.limit * 100.0
        ),
        GradeExcessKind::RailGradeChange => format!(
            "The railway's grade changes by {:.2} % at one joint, the most a railway takes is {:.2} %",
            e.grade * 100.0,
            e.limit * 100.0
        ),
    }
}

/// Bridges whose deck ends at another height than the road or junction it joins: one violation for each such end
/// (see [`bridge_end_steps`]), at the end of the deck, where the step is over [`END_STEP_TOL_M`].
fn end_step_violations(
    net: &PlacedNetwork,
    profiles: &Profiles,
    junctions: &Junctions,
) -> Vec<Violation> {
    bridge_end_steps(net, profiles, junctions)
        .into_iter()
        .filter(|e| e.step.abs() > END_STEP_TOL_M)
        .map(|e| {
            let side = if e.step > 0.0 { "below" } else { "above" };
            let message = if e.crossing {
                format!(
                    "The road beyond the deck of bridge {} is {:.1} m {side} the plane of the {} where it enters its patch: nothing in the project sets heights, look at the site",
                    e.stretch,
                    e.step.abs(),
                    e.what
                )
            } else {
                format!(
                    "The deck of bridge {} ends {:.1} m {side} the {} it joins: nothing in the project sets heights, look at the site",
                    e.stretch,
                    e.step.abs(),
                    e.what
                )
            };
            violation(Rule::BridgeEndStep, e.at, message)
        })
        .collect()
}

/// Bridges whose posts, piers or walls do not reach the ground: one violation for each, where the foot is
/// furthest from it.
fn post_violations(floating: &[PostFloat]) -> Vec<Violation> {
    floating
        .iter()
        .map(|f| {
            violation(
                Rule::BridgePostFloats,
                f.at,
                format!(
                    "The posts of bridge {} stand {:.1} m above the ground at the furthest ({:.1} m is allowed): the model does not reach it",
                    f.stretch,
                    f.by_m + POST_FLOATS_M,
                    POST_FLOATS_M
                ),
            )
        })
        .collect()
}

/// A road left standing over water: one violation for each dip that is reported, where it is.
fn dip_violations(dips: &[(Dip, DipAction)]) -> Vec<Violation> {
    dips.iter()
        .filter(|(_, action)| *action == DipAction::Report)
        .map(|(dip, _)| {
            violation(
                Rule::RoadOverWater,
                dip.at,
                format!(
                    "Road crosses water {:.0} m below it without a bridge; look at it",
                    dip.depth_m
                ),
            )
        })
        .collect()
}

/// Sorts violations the way they are reported: by rule, then by position (x, then y). Deterministic, which is what
/// `build/report.json` and the findings rely on.
pub fn sort_violations(violations: &mut [Violation]) {
    violations.sort_by(|a, b| {
        a.rule
            .cmp(&b.rule)
            .then(a.at.0.total_cmp(&b.at.0))
            .then(a.at.1.total_cmp(&b.at.1))
    });
}

/// The class of a lot in words, for the findings.
fn class_word(class: Option<SurfaceClass>) -> &'static str {
    match class {
        Some(SurfaceClass::Tarmac) => "paved",
        Some(_) => "grass",
        None => "no",
    }
}

/// The findings of the lot stage: what became of every lot (the form, surface class and largest move of a smoothed
/// one, the reason of a surface-only or an excluded one), the steep and the move-limited ones with their numbers
/// against [`LOT_STEEP`] and [`LOT_MAX_MOVE_M`], and every road that is not built or is cut. The position is the
/// lot's centre ([`LotReport`]'s lots) or the place of the road.
#[must_use]
pub fn lot_violations(report: &LotReport, clean: &CleanReport) -> Vec<Violation> {
    let mut out = Vec::new();
    for lot in &report.assessed {
        let at = centre(&lot.area);
        let id = lot.area.id.as_str();
        let (one, _) = lot.area.kind.words();
        let class = class_word(report.class_of(id));
        match lot.outcome {
            Outcome::Smoothed { form } => {
                out.push(violation(
                    Rule::LotSmoothed,
                    at,
                    format!(
                        "Lot {id} ({one}) is smoothed: {form}, {class}, the ground moves by up to {:.2} m",
                        lot.move_max_m,
                        form = form.id()
                    ),
                ));
                if lot.steep {
                    out.push(violation(
                        Rule::LotSteep,
                        at,
                        format!(
                            "Lot {id} ({one}) keeps a slope of {:.0} % (95th percentile), more than the {:.0} % a \
                             vehicle can take across a road",
                            lot.slope_p95 * 100.0,
                            LOT_STEEP * 100.0
                        ),
                    ));
                }
                if let Some(lambda) = report.move_limited(lot) {
                    out.push(violation(
                        Rule::LotMoveLimited,
                        at,
                        format!(
                            "Lot {id} ({one}): its group's surface would move the ground by {:.2} m, more than the \
                             {LOT_MAX_MOVE_M:.1} m a lot may move it; the change is scaled by lambda {lambda:.2}",
                            LOT_MAX_MOVE_M / lambda
                        ),
                    ));
                }
            }
            Outcome::SurfaceOnly { reason } => out.push(violation(
                Rule::LotSurfaceOnly,
                at,
                format!("Lot {id} ({one}) gets a {class} surface only ({reason}), its ground is not shaped"),
            )),
            Outcome::Excluded { reason } => out.push(violation(
                Rule::LotExcluded,
                at,
                format!("Lot {id} ({one}) is left alone ({reason}): no surface, no shaping"),
            )),
        }
    }
    for dropped in &clean.lot_roads {
        out.push(violation(
            Rule::RoadInLotDropped,
            dropped.at,
            format!(
                "Road {} inside lot {} is not built ({:.0} m)",
                dropped.stretch, dropped.lot, dropped.length_m
            ),
        ));
    }
    for entry in &clean.lot_access {
        out.push(violation(
            Rule::RoadInLotDropped,
            entry.entry,
            format!(
                "The access road {} of lot {} is cut {:.0} m inside the lot",
                entry.stretch, entry.lot, entry.cut_m
            ),
        ));
    }
    // an access road the placement dropped behind the cut: the lot has no entry there, and the road is not built
    for entry in &clean.lot_access_unplaced {
        out.push(violation(
            Rule::RoadInLotDropped,
            entry.entry,
            format!(
                "The access road {} of lot {} is lost: the part the cut left is not placed",
                entry.stretch, entry.lot
            ),
        ));
    }
    out
}

/// All the violations of a generated road network, sorted by rule and then by position.
///
/// `water` are the OSM areas of the project; only those with the priority of water count. Bridges may stand
/// in water. `dips` are the dips of the final placement with what was decided about each; a dip that is
/// reported is a violation.
#[must_use]
#[expect(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "one input and one call per kind of violation"
)]
pub fn check_roads(
    net: &PlacedNetwork,
    profiles: &Profiles,
    junctions: &Junctions,
    conformed: &Conformed,
    pieces: &[PieceCheck],
    steep_paths: &[SteepPathSection],
    orphans: &[OrphanedEdit],
    water: &[LandPolygon],
    frame: &MapGeo,
    dips: &[(Dip, DipAction)],
) -> Vec<Violation> {
    let mut out = not_drivable(net, pieces);
    out.extend(
        pieces
            .iter()
            .filter(|p| p.miss_m > crate::checks::MAX_MISS_M)
            .map(|p| {
                violation(
                    Rule::RoadMissesTerrain,
                    p.start,
                    format!("Road piece misses the terrain by {:.1} m", p.miss_m),
                )
            }),
    );
    out.extend(pieces.iter().filter_map(far_from_ground));
    out.extend(steep_paths.iter().map(|s| {
        violation(
            Rule::PathTooSteep,
            s.from,
            format!(
                "Too steep to walk: {:.0}° over {:.0} m",
                s.slope_deg, s.length_m
            ),
        )
    }));
    out.extend(
        profiles
            .excesses
            .iter()
            .map(|e| violation(excess_rule(e.kind), e.at, excess_message(e))),
    );
    out.extend(meeting_violations(net));
    out.extend(end_above_violations(net, profiles, junctions));
    out.extend(water_violations(net, water, frame));
    // a road or a lot over ground the water holds is no finding by its design height: whether it lies under water is
    // measured on what is laid (`crate::water::wet`)
    let told = conformed.conflicts.iter().filter(|c| !c.water || c.rail);
    out.extend(told.map(|c| {
        violation(
            // a place where the water holds the ground is the water's finding, not a conflict of the corridor
            // (water plan Task 5, ruling I1)
            if c.water {
                Rule::RailInWater
            } else {
                Rule::RoadConflict
            },
            c.at,
            if c.water {
                format!(
                    "A railway's height here is {:.1} m away from the bed the water dug: the water holds the ground",
                    c.height_difference_m
                )
            } else if c.held && c.lot {
                format!(
                    "A lot meets ground you shaped by hand {:.1} m away from its height here",
                    c.height_difference_m
                )
            } else if c.held {
                format!(
                    "A road meets ground you shaped by hand {:.1} m away from its height here",
                    c.height_difference_m
                )
            } else if c.bridge {
                format!(
                    "The cut under a bridge's deck and a road want heights {:.1} m apart here",
                    c.height_difference_m
                )
            } else {
                format!(
                    "Two roads want heights {:.1} m apart here",
                    c.height_difference_m
                )
            },
        )
    }));
    out.extend(capped_violations(&conformed.capped));
    out.extend(orphans.iter().map(|o| {
        // an orphaned edit of a pole places nothing (power line design 5.8)
        let message = if o.id.preset == POWER_PRESET {
            format!(
                "The edit of {} matches no power pole that it can change; it is kept in the file and places nothing",
                o.id
            )
        } else if o.id.preset == FOREST_PRESET {
            // the object is kept on its own or nothing is built: the words are true for both (forest objects 5.7)
            format!(
                "The edit of {} has lost its forest object or puts it where it cannot be built; it is kept in the \
                 file",
                o.id
            )
        } else if o.id.preset == ROCK_PRESET {
            format!(
                "The edit of {} has lost its rock or puts it where it cannot be built; it is kept in the file",
                o.id
            )
        } else if o.id.preset == CROSS_PRESET {
            format!(
                "The edit of {} has lost its cross or puts it where it cannot be built; it is kept in the file",
                o.id
            )
        } else {
            format!(
                "The edit of {} no longer matches an object; it is kept where it was",
                o.id
            )
        };
        violation(Rule::OrphanedEdit, o.at, message)
    }));
    out.extend(net.joins_without_junction.iter().map(|&at| {
        violation(
            Rule::JoinWithoutJunction,
            at,
            "Roads end here without a junction piece (the game has none for this pair)".to_string(),
        )
    }));
    out.extend(refused_violations(&net.junctions_refused));
    out.extend(net.tunnels_omitted.iter().map(|(id, at)| {
        violation(
            Rule::TunnelOmitted,
            *at,
            format!("Tunnel {id} has no pieces: real tunnels need terrain holes"),
        )
    }));
    out.extend(underpass_violations(&net.underpasses, &net.levelled));
    out.extend(levelled_violations(net));
    out.extend(clearance_violations(profiles));
    out.extend(duplicate_violations(&net.duplicates));
    out.extend(clean_violations(&net.clean, net));
    out.extend(smooth_violations(net.smooth.as_ref()));
    out.extend(reroute_violations(net.reroute.as_ref()));
    out.extend(junction_violations(junctions));
    out.extend(dip_violations(dips));
    out.extend(not_built_violations(net));
    out.extend(blocks_violations(net));
    out.extend(buried_violations(&conformed.buried, net, profiles));
    out.extend(post_violations(&conformed.floating));
    out.extend(end_step_violations(net, profiles, junctions));
    sort_violations(&mut out);
    out
}
