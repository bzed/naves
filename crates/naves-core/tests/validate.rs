// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The violations of the road build.

#![expect(
    clippy::unwrap_used,
    clippy::cast_precision_loss,
    reason = "test helper code; failing loudly is the point"
)]

use naves_core::bridgekind::CulvertCrossing;
use naves_core::catalog::Family;
use naves_core::checks::{DriveState, PieceCheck, SteepPathSection};
use naves_core::conform::{Conformed, RoadConflict};
use naves_core::dips::{Dip, DipAction};
use naves_core::features::WaterKind;
use naves_core::heightmap::{Heightmap, MapGeo};
use naves_core::junctions::{Junction, JunctionKind, Junctions, Link};
use naves_core::objects::{ObjectId, OrphanedEdit};
use naves_core::osm::LandPolygon;
use naves_core::profile::{GradeExcess, GradeExcessKind, Profiles, RoadStrip};
use naves_core::project::Project;
use naves_core::roadfit::Pose;
use naves_core::roadnet::{JunctionAngles, Levelled};
use naves_core::roadplace::{
    EndShowing, JunctionRefused, PlacedKind, PlacedNetwork, PlacedRoad, RoadGap, RoadKink, Slot,
    Underpass,
};
use naves_core::surface::SurfaceClass;
use naves_core::validate::{
    RAIL_WATER_STEP_M, Rule, Violation, check_roads, culvert_violations, rail_in_water_violations,
    water_test,
};

fn road(index: u32, kind: PlacedKind, at: (f64, f64)) -> PlacedRoad {
    PlacedRoad {
        slot: Slot {
            stretch: "s".to_string(),
            index,
        },
        kind,
        family: Family::Asf3,
        drivable: true,
        model: "m".to_string(),
        origin: Pose {
            x: at.0,
            y: at.1,
            heading: 0.0,
        },
        start: Pose {
            x: at.0,
            y: at.1,
            heading: 0.0,
        },
        end: Pose {
            x: at.0,
            y: at.1 + 25.0,
            heading: 0.0,
        },
        width: 7.0,
        scale: 1.0,
        abreast: 1,
    }
}

fn check(slot: usize, state: DriveState, grade: f64, miss: f64) -> PieceCheck {
    PieceCheck {
        id: "road/test/0".parse().unwrap(),
        slot,
        family: Family::Asf3,
        start: (100.0, 100.0 + 25.0 * slot as f64),
        end: (100.0, 125.0 + 25.0 * slot as f64),
        width: 7.0,
        grade,
        cross_fall: 0.0,
        grade_change: 0.0,
        miss_m: miss,
        off_ground_m: 0.0,
        side_slope: 0.0,
        state,
    }
}

fn conformed() -> Conformed {
    Conformed {
        heightmap: Heightmap {
            size: 2,
            cell_m: 1.0,
            h: vec![0.0; 4],
        },
        max_cut_m: 0.0,
        max_fill_m: 0.0,
        conflicts: Vec::new(),
        capped: Vec::new(),
        buried: Vec::new(),
        floating: Vec::new(),
    }
}

fn net(roads: Vec<PlacedRoad>) -> PlacedNetwork {
    PlacedNetwork {
        chains: vec![(0..roads.len()).collect()],
        roads,
        ..PlacedNetwork::default()
    }
}

fn frame() -> MapGeo {
    MapGeo::new(&Project::new("V", 47.55, 12.975, 1000.0)).unwrap()
}

fn run(
    net: &PlacedNetwork,
    profiles: &Profiles,
    conformed: &Conformed,
    pieces: &[PieceCheck],
    steep: &[SteepPathSection],
    orphans: &[OrphanedEdit],
    water: &[LandPolygon],
) -> Vec<Violation> {
    check_roads(
        net,
        profiles,
        &Junctions::default(),
        conformed,
        pieces,
        steep,
        orphans,
        water,
        &frame(),
        &[],
    )
}

fn only(rule: Rule, violations: &[Violation]) -> Vec<&Violation> {
    violations.iter().filter(|v| v.rule == rule).collect()
}

#[test]
fn a_section_of_undrivable_pieces_is_one_violation() {
    let n = net((0..6)
        .map(|i| road(i, PlacedKind::Piece, (100.0, 100.0 + 25.0 * f64::from(i))))
        .collect());
    let pieces = vec![
        check(0, DriveState::Fine, 0.05, 0.0),
        check(1, DriveState::NotDrivable, 0.40, 0.0),
        check(2, DriveState::NotDrivable, 0.45, 0.0),
        check(3, DriveState::NotDrivable, 0.38, 0.0),
        check(4, DriveState::Fine, 0.05, 0.0),
        check(5, DriveState::NotDrivable, 0.5, 0.0),
    ];
    let v = run(
        &n,
        &Profiles::default(),
        &conformed(),
        &pieces,
        &[],
        &[],
        &[],
    );
    let nd = only(Rule::RoadNotDrivable, &v);
    assert_eq!(nd.len(), 2, "{nd:?}");
    assert!(nd[0].message.contains("75 m"), "{}", nd[0].message);
    assert!(nd[0].message.contains("45 %"), "{}", nd[0].message);
    assert!((nd[0].at.1 - 125.0).abs() < 1e-9);
}

#[test]
fn a_cross_fall_between_the_aim_and_the_limit_is_not_reported() {
    let n = net(vec![road(0, PlacedKind::Piece, (100.0, 100.0))]);
    let mut piece = check(0, DriveState::Fine, 0.10, 0.0);
    piece.cross_fall = 0.12;
    let v = run(
        &n,
        &Profiles::default(),
        &conformed(),
        &[piece],
        &[],
        &[],
        &[],
    );
    assert_eq!(only(Rule::RoadNotDrivable, &v).len(), 0);
}

#[test]
fn a_cross_fall_over_the_limit_says_so() {
    let n = net(vec![road(0, PlacedKind::Piece, (100.0, 100.0))]);
    let mut piece = check(0, DriveState::NotDrivable, 0.10, 0.0);
    piece.cross_fall = 0.24;
    let v = run(
        &n,
        &Profiles::default(),
        &conformed(),
        &[piece],
        &[],
        &[],
        &[],
    );
    let nd = only(Rule::RoadNotDrivable, &v);
    assert_eq!(nd.len(), 1, "{nd:?}");
    assert!(
        nd[0].message.ends_with("(and 24 % across)"),
        "{}",
        nd[0].message
    );
}

#[test]
fn a_piece_that_misses_the_terrain_is_reported() {
    let n = net(vec![road(0, PlacedKind::Piece, (100.0, 100.0))]);
    let v = run(
        &n,
        &Profiles::default(),
        &conformed(),
        &[check(0, DriveState::Fine, 0.0, 0.6)],
        &[],
        &[],
        &[],
    );
    let m = only(Rule::RoadMissesTerrain, &v);
    assert_eq!(m.len(), 1);
    assert!(m[0].message.contains("0.6"), "{}", m[0].message);
    let ok = run(
        &n,
        &Profiles::default(),
        &conformed(),
        &[check(0, DriveState::Fine, 0.0, 0.05)],
        &[],
        &[],
        &[],
    );
    assert_eq!(only(Rule::RoadMissesTerrain, &ok).len(), 0);
}

#[test]
fn a_path_that_is_too_steep_is_reported() {
    let steep = SteepPathSection {
        feature: "p".to_string(),
        from: (1.0, 2.0),
        to: (1.0, 32.0),
        length_m: 30.0,
        slope_deg: 61.0,
    };
    let v = run(
        &PlacedNetwork::default(),
        &Profiles::default(),
        &conformed(),
        &[],
        &[steep],
        &[],
        &[],
    );
    let p = only(Rule::PathTooSteep, &v);
    assert_eq!(p.len(), 1);
    assert!(
        p[0].message.contains("30 m") && p[0].message.contains("61"),
        "{}",
        p[0].message
    );
}

#[test]
fn the_other_rules_each_give_a_violation() {
    let profiles = Profiles {
        excesses: vec![GradeExcess {
            at: (5.0, 6.0),
            kind: GradeExcessKind::Grade,
            grade: 0.2,
            limit: 0.12,
        }],
        ..Profiles::default()
    };
    let mut n = net(vec![]);
    n.gaps.push(RoadGap {
        stretch: "7:1-2".to_string(),
        at: (10.0, 20.0),
        gap_m: 1.5,
        heading_error_deg: 3.0,
        nothing_placed: false,
        short_of_road: false,
    });
    n.kinks.push(RoadKink {
        stretch: "7:1-2".to_string(),
        at: (12.0, 22.0),
        heading_error_deg: 17.5,
    });
    n.joins_without_junction.push((30.0, 40.0));
    n.tunnels_omitted.push(("9:3-4".to_string(), (50.0, 60.0)));
    let mut c = conformed();
    c.conflicts.push(RoadConflict {
        bridge: false,
        at: (70.0, 80.0),
        height_difference_m: 4.0,
        held: false,
        lot: false,
        water: false,
        rail: false,
    });
    c.capped = vec![(90.0, 100.0), (91.0, 100.0), (500.0, 500.0)];
    let orphan = OrphanedEdit {
        id: ObjectId {
            feature: "7:1-2".to_string(),
            preset: "road".to_string(),
            slot: 3,
        },
        at: (11.0, 12.0),
    };
    let v = run(&n, &profiles, &c, &[], &[], &[orphan], &[]);
    for rule in [
        Rule::RoadGrade,
        Rule::RoadGap,
        Rule::RoadKink,
        Rule::JoinWithoutJunction,
        Rule::TunnelOmitted,
        Rule::RoadConflict,
        Rule::OrphanedEdit,
    ] {
        assert_eq!(only(rule, &v).len(), 1, "{rule:?}");
    }
    // the capped places are reported once per region of 50 m
    assert_eq!(only(Rule::EarthworksCapped, &v).len(), 2);
    assert!(only(Rule::RoadGap, &v)[0].message.contains("7:1-2"));
    // a road with nothing placed on it says so
    let mut unplaced = net(vec![]);
    unplaced.gaps.push(RoadGap {
        stretch: "8:3-4".to_string(),
        at: (1.0, 2.0),
        gap_m: 40.0,
        heading_error_deg: 0.0,
        nothing_placed: true,
        short_of_road: false,
    });
    let v2 = run(
        &unplaced,
        &Profiles::default(),
        &conformed(),
        &[],
        &[],
        &[],
        &[],
    );
    let gap = only(Rule::RoadGap, &v2)[0];
    assert!(
        gap.message.contains("8:3-4")
            && gap.message.contains("no pieces")
            && gap.message.contains("40.0"),
        "{}",
        gap.message
    );
    // a kink is its own finding, with the angle and the site, and no gap
    let kink = only(Rule::RoadKink, &v)[0];
    assert!(
        kink.message.contains("17.5") && kink.message.contains("7:1-2"),
        "{}",
        kink.message
    );
    assert_eq!(kink.at, (12.0, 22.0));
    assert!(
        only(Rule::OrphanedEdit, &v)[0]
            .message
            .contains("road/7:1-2/3")
    );
}

#[test]
fn a_grade_and_a_bend_of_the_profile_are_worded_each_their_own_way() {
    let profiles = Profiles {
        excesses: vec![
            GradeExcess {
                at: (5.0, 6.0),
                kind: GradeExcessKind::Grade,
                grade: 0.2,
                limit: 0.12,
            },
            GradeExcess {
                at: (7.0, 8.0),
                // a radius of 40 m against a minimum of 60 m
                kind: GradeExcessKind::VerticalBend,
                grade: 1.0 / 40.0,
                limit: 1.0 / 60.0,
            },
        ],
        ..Profiles::default()
    };
    let v = run(&net(vec![]), &profiles, &conformed(), &[], &[], &[], &[]);
    let found = only(Rule::RoadGrade, &v);
    assert_eq!(found.len(), 2);
    assert_eq!(found[0].message, "Grade 20 % exceeds the limit of 12 %");
    assert_eq!(
        found[1].message,
        "Crest or dip too sharp: vertical radius 40 m, the minimum is 60 m"
    );
}

#[test]
fn rail_excesses_are_the_rail_rules_with_their_own_words() {
    let profiles = Profiles {
        excesses: vec![
            GradeExcess {
                at: (1.0, 2.0),
                kind: GradeExcessKind::RailGrade,
                grade: -0.065,
                limit: 0.04,
            },
            GradeExcess {
                at: (3.0, 4.0),
                kind: GradeExcessKind::RailGradeChange,
                grade: 0.012,
                limit: 0.005,
            },
        ],
        ..Profiles::default()
    };
    let v = run(&net(vec![]), &profiles, &conformed(), &[], &[], &[], &[]);
    // none of them is a road's finding
    assert_eq!(only(Rule::RoadGrade, &v).len(), 0);
    let grade = only(Rule::RailGrade, &v);
    assert_eq!(grade.len(), 1);
    assert_eq!(
        grade[0].message,
        "The railway is 6.5 % steep, the limit is 4.0 %"
    );
    let change = only(Rule::RailGradeChange, &v);
    assert_eq!(change.len(), 1);
    assert_eq!(
        change[0].message,
        "The railway's grade changes by 1.20 % at one joint, the most a railway takes is 0.50 %"
    );
    assert_eq!(Rule::RailGrade.id(), "rail_grade");
    assert_eq!(Rule::RailGradeChange.id(), "rail_grade_change");
    // the rail rules come from the build only
    assert!(Rule::RailGrade.is_build_only() && Rule::RailGradeChange.is_build_only());
}

fn lake() -> LandPolygon {
    // about 450 m across, around the centre of the map
    let ring = vec![
        (47.548, 12.972),
        (47.548, 12.978),
        (47.552, 12.978),
        (47.552, 12.972),
        (47.548, 12.972),
    ];
    LandPolygon {
        class: SurfaceClass::Soil,
        priority: 3,
        outer: ring,
        holes: Vec::new(),
    }
}

#[test]
fn a_road_in_water_is_reported() {
    // the middle of the map is the middle of the lake
    let n = net(vec![
        road(0, PlacedKind::Piece, (250.0, 250.0)),
        road(1, PlacedKind::Piece, (50.0, 50.0)),
    ]);
    let v = run(
        &n,
        &Profiles::default(),
        &conformed(),
        &[],
        &[],
        &[],
        &[lake()],
    );
    let w = only(Rule::RoadInWater, &v);
    assert_eq!(w.len(), 1, "{v:?}");
    assert!((w[0].at.0 - 250.0).abs() < 1e-9);
}

#[test]
fn road_in_water_ignores_bridges() {
    let n = net(vec![road(0, PlacedKind::Bridge, (250.0, 250.0))]);
    let v = run(
        &n,
        &Profiles::default(),
        &conformed(),
        &[],
        &[],
        &[],
        &[lake()],
    );
    assert_eq!(only(Rule::RoadInWater, &v).len(), 0);
    // and only water counts (priority 3), not built-up ground
    let mut town = lake();
    town.priority = 1;
    let n = net(vec![road(0, PlacedKind::Piece, (250.0, 250.0))]);
    assert_eq!(
        only(
            Rule::RoadInWater,
            &run(
                &n,
                &Profiles::default(),
                &conformed(),
                &[],
                &[],
                &[],
                &[town]
            )
        )
        .len(),
        0
    );
}

#[test]
fn a_hole_in_a_lake_is_not_water() {
    let mut with_island = lake();
    with_island.holes.push(vec![
        (47.5495, 12.974),
        (47.5495, 12.976),
        (47.5505, 12.976),
        (47.5505, 12.974),
        (47.5495, 12.974),
    ]);
    let n = net(vec![road(0, PlacedKind::Piece, (250.0, 250.0))]);
    assert_eq!(
        only(
            Rule::RoadInWater,
            &run(
                &n,
                &Profiles::default(),
                &conformed(),
                &[],
                &[],
                &[],
                &[with_island]
            )
        )
        .len(),
        0
    );
}

#[test]
fn violations_are_sorted() {
    let mut n = net(vec![]);
    n.joins_without_junction = vec![(30.0, 40.0), (10.0, 90.0), (10.0, 20.0)];
    n.tunnels_omitted.push(("9:3-4".to_string(), (1.0, 1.0)));
    let v = run(&n, &Profiles::default(), &conformed(), &[], &[], &[], &[]);
    let keys: Vec<(Rule, f64, f64)> = v.iter().map(|x| (x.rule, x.at.0, x.at.1)).collect();
    let mut sorted = keys.clone();
    sorted.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then(a.1.total_cmp(&b.1))
            .then(a.2.total_cmp(&b.2))
    });
    assert_eq!(keys, sorted);
    assert_eq!(v.len(), 4);
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "the list names every rule once, in order"
)]
fn the_rule_ids_are_distinct_snake_case_words() {
    let rules = [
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
    assert_eq!(rules, Rule::ALL);
    let mut ids: Vec<&str> = rules.iter().map(|r| r.id()).collect();
    assert!(
        ids.iter()
            .all(|i| i.chars().all(|c| c.is_ascii_lowercase() || c == '_'))
    );
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), rules.len());
    assert_eq!(Rule::OsmSourceChanged.id(), "osm_source_changed");
    assert_eq!(Rule::OsmSourcesChanged.id(), "osm_sources_changed");
    assert_eq!(
        Rule::VegetationModelMissing.id(),
        "vegetation_model_missing"
    );
    assert_eq!(
        Rule::VegetationModelUntagged.id(),
        "vegetation_model_untagged"
    );
    assert_eq!(Rule::RoadNotDrivable.id(), "road_not_drivable");
    assert_eq!(Rule::RoadDuplicateDropped.id(), "road_duplicate_dropped");
    assert_eq!(Rule::LakeTooShallow.id(), "lake_too_shallow");
    assert_eq!(Rule::BridgeClearance.id(), "bridge_clearance");
    assert_eq!(Rule::BridgeNotBuilt.id(), "bridge_not_built");
    assert_eq!(Rule::BridgeBlocksRoad.id(), "bridge_blocks_road");
    assert_eq!(Rule::BridgeBuried.id(), "bridge_buried");
    assert_eq!(Rule::BridgePostFloats.id(), "bridge_post_floats");
    assert_eq!(Rule::BridgeEndStep.id(), "bridge_end_step");
    assert_eq!(
        Rule::BridgeDeckFarFromGround.id(),
        "bridge_deck_far_from_ground"
    );
    assert_eq!(Rule::BridgePainted.id(), "bridge_painted");
    assert!(Rule::BridgePainted.is_build_only());
    assert_eq!(
        Rule::BridgeClearanceImplausible.id(),
        "bridge_clearance_implausible"
    );
    assert_eq!(Rule::RoadKink.id(), "road_kink");
    assert_eq!(
        Rule::RoadRoundaboutCollapsed.id(),
        "road_roundabout_collapsed"
    );
    assert_eq!(Rule::RoadLoopCollapsed.id(), "road_loop_collapsed");
    assert_eq!(Rule::RoadSidepathDropped.id(), "road_sidepath_dropped");
    assert_eq!(Rule::RoadStubDropped.id(), "road_stub_dropped");
    assert_eq!(Rule::RoadJunctionsMerged.id(), "road_junctions_merged");
    assert_eq!(
        Rule::RoadJunctionsNotMerged.id(),
        "road_junctions_not_merged"
    );
    assert_eq!(Rule::BridgeApproachMade.id(), "bridge_approach_made");
    assert_eq!(Rule::BridgeEndAtJunction.id(), "bridge_end_at_junction");
    assert_eq!(Rule::RampDropped.id(), "ramp_dropped");
    assert_eq!(Rule::RoadCurveWidened.id(), "road_curve_widened");
    assert_eq!(Rule::RoadCurveTooTight.id(), "road_curve_too_tight");
    assert_eq!(Rule::RoadCurvePlanned.id(), "road_curve_planned");
    assert_eq!(Rule::RoadCurveNotPlanned.id(), "road_curve_not_planned");
}

#[test]
fn the_water_rules_have_their_ids_and_are_build_only() {
    // the water stage's findings are the build's: the GUI and the MCP tools have no water of a map to judge
    for (rule, id) in [
        (Rule::WaterwayReversed, "waterway_reversed"),
        (Rule::WaterwayTunnelOmitted, "waterway_tunnel_omitted"),
        (Rule::WaterwayLoopCut, "waterway_loop_cut"),
        (Rule::WaterwayUphill, "waterway_uphill"),
        (Rule::RiverWiderThanPieces, "river_wider_than_pieces"),
        (Rule::WaterLeak, "water_leak"),
        (Rule::WaterStep, "water_step"),
        (Rule::WaterCorner, "water_corner"),
        (Rule::WaterClearance, "water_clearance"),
        (Rule::LakeLeftOut, "lake_left_out"),
        (Rule::WaterAboveRoad, "water_above_road"),
        (Rule::BridgeEndHole, "bridge_end_hole"),
    ] {
        assert_eq!(rule.id(), id);
        assert!(rule.is_build_only(), "{id}");
        assert!(Rule::ALL.contains(&rule), "{id}");
    }
}

#[test]
fn the_simplification_rules_have_their_ids() {
    assert_eq!(Rule::RoadIslandCollapsed.id(), "road_island_collapsed");
    assert_eq!(Rule::RoadIslandKept.id(), "road_island_kept");
    assert_eq!(Rule::RoadBypassDropped.id(), "road_bypass_dropped");
    assert_eq!(Rule::RoadBypassKept.id(), "road_bypass_kept");
    assert_eq!(
        Rule::RoadCarriagewaysMerged.id(),
        "road_carriageways_merged"
    );
    assert_eq!(Rule::RoadCarriagewaysKept.id(), "road_carriageways_kept");
}

#[test]
fn the_square_join_rules_have_their_ids() {
    assert_eq!(Rule::RoadJoinSquared.id(), "road_join_squared");
    assert_eq!(Rule::RoadJoinNotSquared.id(), "road_join_not_squared");
}

#[test]
fn a_square_join_is_a_finding() {
    use naves_core::netclean::square::{NotSquared, SquaredJoin};
    let mut n = net(vec![]);
    n.clean.squared.push(SquaredJoin {
        stretch: "2:2-4".to_string(),
        onto: "1:2-3".to_string(),
        angle_deg: 30.0,
        shift_m: 10.0,
        at: (1.0, 2.0),
    });
    n.clean.not_squared.push(NotSquared {
        stretch: "5:5-6".to_string(),
        angle_deg: 10.0,
        reason: "too_far",
        at: (3.0, 4.0),
    });
    let v = run(&n, &Profiles::default(), &conformed(), &[], &[], &[], &[]);
    let found = only(Rule::RoadJoinSquared, &v);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].at, (1.0, 2.0));
    assert!(found[0].message.contains("2:2-4"), "{}", found[0].message);
    assert!(
        found[0].message.contains("30 degrees"),
        "{}",
        found[0].message
    );
    assert!(found[0].message.contains("10.0 m"), "{}", found[0].message);
    let kept = only(Rule::RoadJoinNotSquared, &v);
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].at, (3.0, 4.0));
    assert!(kept[0].message.contains("too_far"));
}

#[test]
fn a_widened_curve_and_a_curve_that_cannot_be_built_are_findings_at_their_place() {
    use naves_core::smooth::{SmoothReport, WidenedZone};
    let zone = |at: (f64, f64), after: f64, outward: f64, plate: bool| WidenedZone {
        at,
        stretches: vec!["7:1-2".to_string()],
        radius_before_m: 10.0,
        radius_after_m: after,
        radius_wanted_m: 25.0,
        max_outward_m: outward,
        max_inward_m: 0.0,
        reached: !plate,
        plate_candidate: plate,
        blocked_by_water: false,
    };
    let mut n = net(vec![]);
    n.smooth = Some(SmoothReport {
        chains: 1,
        kept: Vec::new(),
        skipped_short: 0,
        max_move_m: 0.0,
        tight_before_m: 0.0,
        tight_after_m: 0.0,
        per_stretch: Vec::new(),
        zones: vec![
            zone((1.0, 2.0), 25.0, 3.5, false),
            zone((3.0, 4.0), 12.0, 0.0, true),
            // a zone that did not move is no finding
            zone((5.0, 6.0), 25.0, 0.0, false),
            // a zone that widening would have put in water stays as drawn: it is too tight too
            {
                let mut z = zone((7.0, 8.0), 25.0, 0.0, false);
                z.blocked_by_water = true;
                z
            },
        ],
        max_outward_m: 3.5,
        widen_failed: Vec::new(),
        points_before: 0,
        points_fitted: 0,
        points_after: 0,
    });
    let v = run(&n, &Profiles::default(), &conformed(), &[], &[], &[], &[]);
    let widened = only(Rule::RoadCurveWidened, &v);
    assert_eq!(widened.len(), 1);
    assert_eq!(widened[0].at, (1.0, 2.0));
    assert!(
        widened[0].message.contains("7:1-2"),
        "{}",
        widened[0].message
    );
    let tight = only(Rule::RoadCurveTooTight, &v);
    assert_eq!(tight.len(), 2);
    assert_eq!(tight[1].at, (7.0, 8.0));
    assert!(tight[1].message.contains("water"), "{}", tight[1].message);
    assert_eq!(tight[0].at, (3.0, 4.0));
    assert!(
        tight[0].message.contains("12.0") && tight[0].message.contains("25.0"),
        "{}",
        tight[0].message
    );
    assert!(n.smooth.as_ref().unwrap().summary().contains("1 plate"));
}

/// A planned zone of `7:1-2` for the planning findings: radii and grades that the assertions pick up in
/// the messages.
fn reroute_zone(
    at: (f64, f64),
    planned_grade: f64,
    relax: usize,
) -> naves_core::reroute::PlannedZone {
    use naves_core::reroute::{AnchorKind, PlannedZone, ZoneOutcome};
    PlannedZone {
        id: format!("7:1-2#{relax}"),
        at,
        stretches: vec!["7:1-2".to_string()],
        legs: 1,
        anchors: (AnchorKind::Line, AnchorKind::Line),
        junction: None,
        partner: None,
        outcome: ZoneOutcome::Planned,
        radius_before_m: 4.0,
        radius_wanted_m: 10.0,
        radius_after_m: 10.5,
        length_before_m: 40.0,
        length_after_m: 42.0,
        max_stray_m: 1.5,
        drawn_grade: 0.05,
        drawn_grade_window: 0.09,
        planned_grade,
        grade_limit: 0.14,
        relax_steps: relax,
        climb_m: 1.0,
        earthwork_m2: 2.5,
        cut_max_m: 0.2,
        fill_max_m: 0.3,
        states: 42,
        weight: Some(1.0),
        budget_exhausted: false,
        original_feasible: true,
        candidate: None,
    }
}

#[test]
fn a_planned_curve_names_how_much_steeper_than_drawn_it_is() {
    use naves_core::reroute::RerouteReport;
    let mut relaxed = reroute_zone((3.0, 4.0), 0.20, 1);
    relaxed.drawn_grade = 0.12;
    relaxed.grade_limit = 0.22;
    // a relaxed route whose steepest step is under the drawn mean: the figure is cut at zero
    let mut clamped = reroute_zone((7.0, 9.0), 0.14, 3);
    clamped.drawn_grade = 0.20;
    let mut n = net(vec![]);
    n.reroute = Some(RerouteReport {
        zones: vec![reroute_zone((1.0, 2.0), 0.14, 0), relaxed, clamped],
        kept_zones: Vec::new(),
        tight_before_m: 60.0,
        tight_after_m: 20.0,
        max_stray_m: 1.5,
        steeper_than_drawn: 1,
        reverted: 0,
        kept_sampled_routes: 0,
        points_before: 30,
        points_after: 30,
        states: 42,
        skipped: Vec::new(),
    });
    let v = run(&n, &Profiles::default(), &conformed(), &[], &[], &[], &[]);
    let planned = only(Rule::RoadCurvePlanned, &v);
    assert_eq!(planned.len(), 3);
    assert_eq!(planned[0].at, (1.0, 2.0));
    assert!(
        planned[0].message.contains("4.0") && planned[0].message.contains("10.5"),
        "{}",
        planned[0].message
    );
    assert!(
        !planned[0].message.contains("steeper"),
        "a zone planned at its own limit is not steeper than drawn: {}",
        planned[0].message
    );
    assert_eq!(planned[1].at, (3.0, 4.0));
    assert!(
        planned[1].message.contains("8.0 points steeper than drawn"),
        "{}",
        planned[1].message
    );
    assert_eq!(planned[2].at, (7.0, 9.0));
    assert!(
        planned[2].message.contains("0.0 points steeper than drawn")
            && !planned[2].message.contains("-6.0"),
        "a relaxed route that is not steeper than drawn reads zero, never negative: {}",
        planned[2].message
    );
    assert!(
        only(Rule::RoadCurveNotPlanned, &v).is_empty(),
        "a planned zone keeps no warning"
    );
}

#[test]
fn a_kept_curve_names_its_reason_and_the_radius_it_keeps() {
    use naves_core::reroute::{Candidate, KeptReason, RerouteReport, ZoneOutcome};
    let mut held = reroute_zone((5.0, 6.0), 0.0, 0);
    held.outcome = ZoneOutcome::Kept {
        reason: KeptReason::Held,
        detail: "anchors_close".to_string(),
    };
    held.candidate = Some(Candidate::Plate);
    held.weight = None;
    // no leg of the zone moved: the radius it keeps is the drawn one
    held.max_stray_m = 0.0;
    // a kept zone with a planned leg: the drawn radius of the kept leg is the one that stays
    let mut partly = reroute_zone((9.0, 8.0), 0.14, 2);
    partly.outcome = ZoneOutcome::Kept {
        reason: KeptReason::Held,
        detail: "route_of 7:1-2#1".to_string(),
    };
    partly.max_stray_m = 1.5;
    partly.weight = None;
    let mut n = net(vec![]);
    n.reroute = Some(RerouteReport {
        zones: vec![held, partly],
        kept_zones: vec![("7:1-2#0".to_string(), "anchors_close".to_string())],
        tight_before_m: 60.0,
        tight_after_m: 20.0,
        max_stray_m: 1.5,
        steeper_than_drawn: 1,
        reverted: 0,
        kept_sampled_routes: 0,
        points_before: 30,
        points_after: 30,
        states: 42,
        skipped: Vec::new(),
    });
    let v = run(&n, &Profiles::default(), &conformed(), &[], &[], &[], &[]);
    let not_planned = only(Rule::RoadCurveNotPlanned, &v);
    assert_eq!(not_planned.len(), 2);
    assert_eq!(not_planned[0].at, (5.0, 6.0));
    assert!(not_planned[0].message.contains("keeps its drawn line"));
    assert!(
        not_planned[0].message.contains("held")
            && not_planned[0].message.contains("anchors_close")
            && not_planned[0].message.contains("4.0")
            && not_planned[0].message.contains("10.0"),
        "the radius of a zone that keeps its line is the drawn one: {}",
        not_planned[0].message
    );
    assert_eq!(not_planned[1].at, (9.0, 8.0));
    assert!(
        not_planned[1].message.contains("partly planned") && not_planned[1].message.contains("4.0"),
        "a kept zone with a planned leg names the tighter of its radii: {}",
        not_planned[1].message
    );
    assert!(
        !not_planned[1].message.contains("10.5"),
        "the radius of the planned leg hides the kept bend: {}",
        not_planned[1].message
    );
    assert!(
        only(Rule::RoadCurvePlanned, &v).is_empty(),
        "a kept zone keeps no information"
    );
}

#[test]
fn every_change_of_the_clean_up_is_a_finding_at_its_place() {
    use naves_core::catalog::Family;
    use naves_core::netclean::{
        Approach, ApproachKind, DroppedSidepath, DroppedStub, MergedJunction, NotMerged,
    };
    use naves_core::roadnet::Ring;
    let mut n = net(vec![]);
    n.clean.roundabouts.push(Ring {
        stretches: vec![0],
        centre: (1.0, 2.0),
        radius: 6.0,
        family: Family::City,
        roundabout: true,
    });
    // a turning loop of an ordinary road: a finding of its own, not a roundabout
    n.clean.roundabouts.push(Ring {
        stretches: vec![1],
        centre: (15.0, 16.0),
        radius: 5.0,
        family: Family::City,
        roundabout: false,
    });
    n.clean.sidepaths.push(DroppedSidepath {
        stretch: "7:1-2".to_string(),
        road: "8:3-4".to_string(),
        from_m: 10.0,
        to_m: 90.0,
        at: (3.0, 4.0),
        connectors: vec![],
    });
    n.clean.stubs.push(DroppedStub {
        stretch: "9:5-6".to_string(),
        length_m: 4.0,
        at: (5.0, 6.0),
    });
    n.clean.merged.push(MergedJunction {
        kept: 10,
        merged: vec![11],
        removed: vec![],
        at: (7.0, 8.0),
    });
    n.clean.not_merged.push(NotMerged {
        nodes: vec![20, 21],
        reason: "a roundabout is among the junctions",
        at: (11.0, 12.0),
    });
    n.clean.approaches.push(Approach {
        bridge: "12:1-2".to_string(),
        end: 1,
        kind: ApproachKind::SideRoadsMoved,
        moved: vec![],
        at: (9.0, 10.0),
    });
    n.clean.no_approach.push(naves_core::netclean::NoApproach {
        bridge: "13:1-2".to_string(),
        end: 0,
        reason: "no_room",
        at: (13.0, 14.0),
    });
    let v = run(&n, &Profiles::default(), &conformed(), &[], &[], &[], &[]);
    for (rule, at) in [
        (Rule::RoadRoundaboutCollapsed, (1.0, 2.0)),
        (Rule::RoadLoopCollapsed, (15.0, 16.0)),
        (Rule::RoadSidepathDropped, (3.0, 4.0)),
        (Rule::RoadStubDropped, (5.0, 6.0)),
        (Rule::RoadJunctionsMerged, (7.0, 8.0)),
        (Rule::RoadJunctionsNotMerged, (11.0, 12.0)),
        (Rule::BridgeApproachMade, (9.0, 10.0)),
        (Rule::BridgeEndAtJunction, (13.0, 14.0)),
    ] {
        let found = only(rule, &v);
        assert_eq!(found.len(), 1, "{rule:?}");
        assert_eq!(found[0].at, at);
    }
}

#[test]
fn an_island_is_a_finding() {
    use naves_core::netclean::island::{CollapsedIsland, KeptIsland, MovedNode};
    let mut n = net(vec![]);
    n.clean.islands.push(CollapsedIsland {
        dropped: vec!["3:6-2".to_string(), "4:6-3".to_string()],
        spine: vec!["1:2-3".to_string()],
        moved: vec![MovedNode {
            node: 6,
            onto: 6,
            by_m: 12.0,
        }],
        midline: false,
        area_m2: 60.0,
        arms: 3,
        at: (1.0, 2.0),
    });
    n.clean.islands_kept.push(KeptIsland {
        stretches: vec!["5:1-2".to_string()],
        reason: "rounds",
        at: (3.0, 4.0),
    });
    let v = run(&n, &Profiles::default(), &conformed(), &[], &[], &[], &[]);
    let found = only(Rule::RoadIslandCollapsed, &v);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].at, (1.0, 2.0));
    assert!(
        found[0].message.contains("3:6-2, 4:6-3"),
        "{}",
        found[0].message
    );
    assert!(found[0].message.contains("12.0 m"), "{}", found[0].message);
    let kept = only(Rule::RoadIslandKept, &v);
    assert_eq!(kept.len(), 1);
    assert!(kept[0].message.contains("rounds"));
}

#[test]
fn a_bypass_is_a_finding() {
    use naves_core::netclean::bypass::{DroppedBypass, KeptBypass};
    let mut n = net(vec![]);
    n.clean.bypasses.push(DroppedBypass {
        dropped: vec!["2:2-3".to_string()],
        road: "1:2-3".to_string(),
        length_m: 70.0,
        way_m: 30.0,
        reach_m: 20.0,
        at: (5.0, 6.0),
    });
    n.clean.bypasses_kept.push(KeptBypass {
        stretches: vec!["7:4-5".to_string()],
        road: "1:4-5".to_string(),
        reason: "higher_road",
        at: (7.0, 8.0),
    });
    let v = run(&n, &Profiles::default(), &conformed(), &[], &[], &[], &[]);
    let found = only(Rule::RoadBypassDropped, &v);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].at, (5.0, 6.0));
    assert!(found[0].message.contains("2:2-3"), "{}", found[0].message);
    assert!(found[0].message.contains("1:2-3"), "{}", found[0].message);
    let kept = only(Rule::RoadBypassKept, &v);
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].at, (7.0, 8.0));
    assert!(kept[0].message.contains("7:4-5"), "{}", kept[0].message);
    assert!(kept[0].message.contains("higher_road"));
}

#[test]
fn a_carriageway_pair_is_a_finding() {
    use naves_core::netclean::carriageway::{KeptCarriageways, MergedCarriageways};
    let mut n = net(vec![]);
    n.clean.carriageways.push(MergedCarriageways {
        a: vec!["1:1-2".to_string()],
        b: vec!["2:3-4".to_string()],
        into: vec!["1/pair1".to_string()],
        dropped: vec!["7:20-21".to_string()],
        run_m: 200.0,
        moved_m: 3.0,
        at: (1.0, 2.0),
    });
    n.clean.carriageways_kept.push(KeptCarriageways {
        a: vec!["5:1-2".to_string()],
        b: vec!["6:3-4".to_string()],
        reason: "bridges_apart",
        at: (3.0, 4.0),
    });
    let v = run(&n, &Profiles::default(), &conformed(), &[], &[], &[], &[]);
    let found = only(Rule::RoadCarriagewaysMerged, &v);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].at, (1.0, 2.0));
    assert!(found[0].message.contains("200 m"), "{}", found[0].message);
    assert!(found[0].message.contains("3.0 m"), "{}", found[0].message);
    assert!(found[0].message.contains("7:20-21"), "{}", found[0].message);
    let kept = only(Rule::RoadCarriagewaysKept, &v);
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].at, (3.0, 4.0));
    assert!(kept[0].message.contains("bridges_apart"));
}

#[test]
fn an_osm_bridge_without_parts_is_a_finding_and_a_fill_is_not() {
    use naves_core::bridgekind::{BridgeFit, BridgeKind, Fallback, Lead, RoomEnd};
    let fit = |id: &str, fallback: Vec<Fallback>, at: (f64, f64)| BridgeFit {
        added: false,
        stretches: vec![id.to_string()],
        stretch: id.to_string(),
        at,
        family: Family::Asf1,
        length: 10.4,
        own_turn_deg: 0.0,
        kind: BridgeKind::Fill,
        part_length: 0.0,
        grown: (0.0, 0.0),
        part_start: 0.0,
        lead: (Lead::Unbuilt, Lead::Unbuilt),
        turn_deg: (0.0, 0.0),
        room: (0.0, 0.0),
        room_end: (RoomEnd::Junction, RoomEnd::Junction),
        fallback,
        slid: 0.0,
        below: Vec::new(),
        on_embankment: false,
        line: None,
    };
    let mut n = net(vec![]);
    n.bridge_fits = vec![
        fit("7:1-2", vec![Fallback::NoParts], (5.0, 6.0)),
        // filled because it is short: no finding
        fit("8:3-4", vec![], (1.0, 1.0)),
    ];
    let v = run(&n, &Profiles::default(), &conformed(), &[], &[], &[], &[]);
    let found = only(Rule::BridgeNotBuilt, &v);
    assert_eq!(found.len(), 1, "{v:?}");
    assert_eq!(found[0].at, (5.0, 6.0));
    assert!(
        found[0].message.contains("7:1-2") && found[0].message.contains("10 m"),
        "{}",
        found[0].message
    );
}

#[test]
fn a_junction_on_the_end_of_plain_road_is_no_finding() {
    use naves_core::bridgekind::{BridgeFit, BridgeKind, Lead, RoomEnd};
    use naves_core::netclean::NoApproach;
    let fit = |id: &str, kind: BridgeKind| BridgeFit {
        added: false,
        stretches: vec![id.to_string()],
        stretch: id.to_string(),
        at: (1.0, 2.0),
        family: Family::Asf1,
        length: 20.0,
        own_turn_deg: 0.0,
        kind,
        part_length: 0.0,
        grown: (0.0, 0.0),
        part_start: 0.0,
        lead: (Lead::Unbuilt, Lead::Unbuilt),
        turn_deg: (0.0, 0.0),
        room: (0.0, 0.0),
        room_end: (RoomEnd::Junction, RoomEnd::Junction),
        fallback: Vec::new(),
        slid: 0.0,
        below: Vec::new(),
        on_embankment: false,
        line: None,
    };
    let mut n = net(vec![]);
    n.clean.no_approach = ["13:1-2", "14:1-2", "15:1-2"]
        .iter()
        .map(|id| NoApproach {
            bridge: (*id).to_string(),
            end: 0,
            reason: "no_room",
            at: (13.0, 14.0),
        })
        .collect();
    n.bridge_fits = vec![
        // plain road: a junction on its end is what levelling and filling make on purpose
        fit("13:1-2", BridgeKind::Embankment),
        fit("14:1-2", BridgeKind::Fill),
        // a part whose end a junction could sit on: the finding stays
        fit(
            "15:1-2",
            BridgeKind::Panels {
                count: 2,
                abreast: 1,
                scale: 1.0,
            },
        ),
    ];
    let v = run(&n, &Profiles::default(), &conformed(), &[], &[], &[], &[]);
    let found = only(Rule::BridgeEndAtJunction, &v);
    assert_eq!(found.len(), 1, "{v:?}");
    assert!(found[0].message.contains("15:1-2"), "{}", found[0].message);
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one scenario: decks, roads below, fits and the findings"
)]
fn a_bridge_on_the_road_below_is_a_finding_with_the_missing_metres_where_the_road_is_placed() {
    use naves_core::bridgefit::{BelowFit, mark_placed};
    use naves_core::bridgekind::{BridgeFit, BridgeKind, Lead, RoomEnd};
    let below = |lower: &str, at: (f64, f64), missing: f64| BelowFit {
        lower: lower.to_string(),
        at,
        station: 10.0,
        interval: (2.0, 20.0),
        missing,
        placed: true,
    };
    let fit = |id: &str, below: Vec<BelowFit>| BridgeFit {
        added: false,
        stretches: vec![id.to_string()],
        stretch: id.to_string(),
        at: (0.0, 0.0),
        family: Family::Asf1,
        length: 25.0,
        own_turn_deg: 0.0,
        kind: BridgeKind::Fill,
        part_length: 0.0,
        grown: (0.0, 0.0),
        part_start: 0.0,
        lead: (Lead::Unbuilt, Lead::Unbuilt),
        turn_deg: (0.0, 0.0),
        room: (0.0, 0.0),
        room_end: (RoomEnd::Junction, RoomEnd::Junction),
        fallback: Vec::new(),
        slid: 0.0,
        below,
        on_embankment: false,
        line: None,
    };
    // the placed decks (a step of a grid each: 12 m wide, running north), and the roads below them: one part
    // split from "5:7-8" by the dip pass crossing under the deck of "9:1-2", the road "5:7-8" itself under the
    // deck of "4:3-4", and "6:7-8" laid 12 m beside the first deck, which it does not run under
    let piece = |stretch: &str, kind: PlacedKind, from: (f64, f64), to: (f64, f64), width: f64| {
        let mut r = road(0, kind, from);
        r.slot.stretch = stretch.to_string();
        r.start = Pose {
            x: from.0,
            y: from.1,
            heading: 0.0,
        };
        r.end = Pose {
            x: to.0,
            y: to.1,
            heading: 0.0,
        };
        r.width = width;
        r
    };
    let mut n = net(vec![
        piece(
            "9:1-2",
            PlacedKind::Bridge,
            (300.0, 30.0),
            (300.0, 50.0),
            12.0,
        ),
        piece(
            "4:3-4",
            PlacedKind::Bridge,
            (300.0, 20.0),
            (300.0, 35.0),
            12.0,
        ),
        piece(
            "5:7-8/after1",
            PlacedKind::Piece,
            (290.0, 40.0),
            (310.0, 40.0),
            10.0,
        ),
        piece(
            "5:7-8|9:1-2",
            PlacedKind::Junction,
            (290.0, 30.0),
            (310.0, 30.0),
            10.0,
        ),
        piece(
            "6:7-8",
            PlacedKind::Piece,
            (312.0, 20.0),
            (312.0, 60.0),
            10.0,
        ),
    ]);
    n.bridge_fits = vec![
        fit(
            "9:1-2",
            vec![
                below("5:7-8", (300.0, 40.0), 7.31),
                // nothing missing there
                below("5:7-8", (300.0, 41.0), 0.0),
                // the lower road is not under the deck
                below("6:7-8", (500.0, 40.0), 3.0),
                // a rounding sliver is no finding
                below("5:7-8", (300.0, 42.0), 0.01),
            ],
        ),
        fit("4:3-4", vec![below("5:7-8", (300.0, 30.0), 1.5)]),
    ];
    // no graph: the road below is found by its own stretch id, as the pieces of this fixture carry it
    mark_placed(
        &mut n.bridge_fits,
        &n.roads,
        &naves_core::roadnet::RoadGraph::default(),
    );
    let placed: Vec<bool> = n.bridge_fits[0].below.iter().map(|b| b.placed).collect();
    assert_eq!(placed, [true, true, false, true]);
    let v = run(&n, &Profiles::default(), &conformed(), &[], &[], &[], &[]);
    let found = only(Rule::BridgeBlocksRoad, &v);
    // sorted by position, not by bridge
    assert_eq!(found.len(), 2, "{v:?}");
    assert_eq!(found[0].at, (300.0, 30.0));
    assert_eq!(found[1].at, (300.0, 40.0));
    assert!(
        found[1].message.contains("9:1-2")
            && found[1].message.contains("5:7-8")
            && found[1].message.contains("7.3 m")
            && found[1].message.contains("18.0 m"),
        "{}",
        found[1].message
    );
    // the same input gives the same list
    let again = run(&n, &Profiles::default(), &conformed(), &[], &[], &[], &[]);
    assert_eq!(v, again);
}

#[test]
fn buried_ground_and_floating_posts_are_findings_with_their_place_and_numbers() {
    use naves_core::conform::{Buried, Holder, PostFloat};
    let mut c = conformed();
    c.buried = vec![Buried {
        stretch: "9:1-2".to_string(),
        at: (300.0, 40.0),
        above_m: 1.26,
        vertices: 7,
        holder: Holder::Patch((300.0, 41.0)),
        guarded: false,
    }];
    c.floating = vec![
        PostFloat {
            stretch: "4:3-4".to_string(),
            at: (100.0, 20.0),
            by_m: 3.5,
        },
        PostFloat {
            stretch: "5:3-4".to_string(),
            at: (100.0, 10.0),
            by_m: 0.2,
        },
    ];
    let n = net(vec![]);
    let v = run(&n, &Profiles::default(), &c, &[], &[], &[], &[]);
    let buried = only(Rule::BridgeBuried, &v);
    assert_eq!(buried.len(), 1, "{v:?}");
    assert_eq!(buried[0].at, (300.0, 40.0));
    assert!(
        buried[0].message.contains("9:1-2")
            && buried[0].message.contains("1.3 m")
            && buried[0].message.contains("7 places")
            && buried[0]
                .message
                .contains("above the underside of its deck")
            && buried[0]
                .message
                .contains("held by a level patch at (300, 41)")
            && !buried[0].message.contains("could not be cut"),
        "{}",
        buried[0].message
    );
    // within the end guard the number is above the deck's surface; nobody holding it is said once
    c.buried[0].guarded = true;
    c.buried[0].holder = Holder::None;
    let v = run(&n, &Profiles::default(), &c, &[], &[], &[], &[]);
    let guarded = only(Rule::BridgeBuried, &v);
    assert!(
        guarded[0]
            .message
            .contains("1.3 m above the deck at 7 places, held by no road")
            && !guarded[0].message.contains("underside")
            && !guarded[0].message.contains("could not be cut"),
        "{}",
        guarded[0].message
    );
    c.buried[0].guarded = false;
    c.buried[0].holder = Holder::Patch((300.0, 41.0));
    let floats = only(Rule::BridgePostFloats, &v);
    // sorted by position
    assert_eq!(floats.len(), 2, "{v:?}");
    assert_eq!(floats[0].at, (100.0, 10.0));
    assert!(
        floats[1].message.contains("4:3-4") && floats[1].message.contains("4.0 m"),
        "{}",
        floats[1].message
    );
    let again = run(&n, &Profiles::default(), &c, &[], &[], &[], &[]);
    assert_eq!(again, run(&n, &Profiles::default(), &c, &[], &[], &[], &[]));
}

#[test]
fn a_buried_deck_held_by_a_strip_names_the_road_nearest_to_it() {
    use naves_core::conform::{Buried, Holder};
    // the strip's first segments are roads kilometres away, its last one is the road the deck stands in
    let mut n = net(vec![
        road(0, PlacedKind::Piece, (3000.0, 3000.0)),
        road(1, PlacedKind::Piece, (2000.0, 2000.0)),
        road(2, PlacedKind::Piece, (1000.0, 1000.0)),
        road(3, PlacedKind::Piece, (300.0, 40.0)),
        road(4, PlacedKind::Piece, (300.0, 70.0)),
    ]);
    for (slot, stretch) in ["1:1-2", "2:1-2", "3:1-2", "7:1-9", "7:1-9"]
        .into_iter()
        .enumerate()
    {
        n.roads[slot].slot.stretch = stretch.to_string();
    }
    let mut c = conformed();
    c.buried = vec![Buried {
        stretch: "9:1-2".to_string(),
        at: (300.0, 40.0),
        above_m: 1.2,
        vertices: 3,
        holder: Holder::Strip(0),
        guarded: false,
    }];
    let joints: Vec<(f64, f64, f64)> = (0..=5u32)
        .map(|k| (100.0, 100.0 + 25.0 * f64::from(k), 0.0))
        .collect();
    let profiles = Profiles {
        strips: vec![strip(&[0, 1, 2, 3, 4], &joints, &[])],
        ..Profiles::default()
    };
    let v = run(&n, &profiles, &c, &[], &[], &[], &[]);
    let buried = only(Rule::BridgeBuried, &v);
    assert_eq!(buried.len(), 1, "{v:?}");
    assert!(
        buried[0]
            .message
            .contains("held by the road 7:1-9, 3:1-2, 2:1-2"),
        "{}",
        buried[0].message
    );
}

// the build shapes the ground with strips of railway beds beside the roads' own, which are not in the profiles
#[test]
fn a_buried_deck_held_by_a_strip_that_is_no_road_says_what_holds_it() {
    use naves_core::conform::{Buried, Holder};
    let mut c = conformed();
    c.buried = vec![Buried {
        stretch: "9:1-2".to_string(),
        at: (300.0, 40.0),
        above_m: 1.2,
        vertices: 3,
        holder: Holder::Strip(1),
        guarded: false,
    }];
    let profiles = Profiles {
        strips: vec![strip(&[], &[], &[])],
        ..Profiles::default()
    };
    let v = run(&net(vec![]), &profiles, &c, &[], &[], &[], &[]);
    let buried = only(Rule::BridgeBuried, &v);
    assert_eq!(buried.len(), 1, "{v:?}");
    assert!(
        buried[0]
            .message
            .ends_with("held by the bed of a railway or the ground shaped beside it"),
        "{}",
        buried[0].message
    );
}

#[test]
fn a_dropped_duplicate_is_one_finding_at_its_middle() {
    let mut n = net(vec![]);
    n.duplicates.push(naves_core::roadnet::DroppedDuplicate {
        stretch: "7:1-2".to_string(),
        kept: "8:3-4".to_string(),
        from_m: 10.0,
        to_m: 90.0,
        at: (45.0, 5.0),
    });
    let v = run(&n, &Profiles::default(), &conformed(), &[], &[], &[], &[]);
    let found = only(Rule::RoadDuplicateDropped, &v);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].at, (45.0, 5.0));
    assert!(found[0].message.contains("7:1-2") && found[0].message.contains("8:3-4"));
    assert!(found[0].message.contains("80 m"), "{}", found[0].message);
}

#[test]
fn a_junction_pair_too_close_for_its_heights_is_a_violation() {
    let at = |x: f64, height: f64| Junction {
        at: (x, 40.0),
        kind: JunctionKind::Join,
        ground: height,
        height,
        rank: 3,
        patch_m: 3.5,
        stretches: std::collections::BTreeSet::new(),
        lower: std::collections::BTreeSet::new(),
        gradient: (0.0, 0.0),
        tilt_axis: None,
        tilt_cap: 0.0,
        fixed: false,
    };
    let junctions = Junctions {
        rings: Vec::new(),
        lots: Vec::new(),
        bridge_lines: Vec::new(),
        points: vec![at(100.0, 100.0), at(160.0, 112.0)],
        links: vec![Link {
            a: 0,
            b: 1,
            length: 50.0,
            ceiling: 0.12,
            a_at: (0.0, 0.0),
            b_at: (0.0, 0.0),
        }],
        unresolved: vec![0],
    };
    let v = check_roads(
        &net(Vec::new()),
        &Profiles::default(),
        &junctions,
        &conformed(),
        &[],
        &[],
        &[],
        &[],
        &frame(),
        &[],
    );
    let found = only(Rule::JunctionTooSteep, &v);
    assert_eq!(found.len(), 1, "{v:?}");
    assert_eq!(found[0].rule.id(), "junction_too_steep");
    assert_eq!(found[0].at, (130.0, 40.0));
    assert_eq!(
        found[0].message,
        "Junctions too close for their heights: 12.0 m over 50 m"
    );
    // a junction set without unresolved links makes none
    assert_eq!(
        only(
            Rule::JunctionTooSteep,
            &run(
                &net(Vec::new()),
                &Profiles::default(),
                &conformed(),
                &[],
                &[],
                &[],
                &[]
            )
        )
        .len(),
        0
    );
}

fn far_check(slot: usize, off_ground_m: f64, side_slope: f64) -> PieceCheck {
    PieceCheck {
        off_ground_m,
        side_slope,
        ..check(slot, DriveState::Fine, 0.05, 0.0)
    }
}

fn far_from_ground(pieces: &[PieceCheck]) -> Vec<Violation> {
    let roads: Vec<PlacedRoad> = (0..pieces.len())
        .map(|i| road(u32::try_from(i).unwrap(), PlacedKind::Piece, (100.0, 100.0)))
        .collect();
    let v = run(
        &net(roads),
        &Profiles::default(),
        &conformed(),
        pieces,
        &[],
        &[],
        &[],
    );
    only(Rule::RoadFarFromGround, &v)
        .into_iter()
        .cloned()
        .collect()
}

#[test]
fn a_deep_cut_on_flat_ground_is_reported_and_the_same_cut_on_a_mountainside_is_not() {
    let far = far_from_ground(&[far_check(0, -40.0, 0.05), far_check(1, -40.0, 0.60)]);
    assert_eq!(far.len(), 1, "{far:?}");
    assert_eq!(far[0].rule.id(), "road_far_from_ground");
    assert_eq!(far[0].message, "Cut 40.0 m deep; 30 m fit this ground");
}

#[test]
fn an_embankment_over_the_allowance_is_reported_and_nan_or_a_small_height_is_not() {
    let far = far_from_ground(&[
        far_check(0, 70.0, 0.40),
        far_check(1, 64.0, 0.40),
        far_check(2, f64::NAN, 0.0),
        far_check(3, 30.0, f64::NAN),
    ]);
    assert_eq!(far.len(), 1, "{far:?}");
    assert_eq!(
        far[0].message,
        "Embankment 70.0 m high; 65 m fit this ground"
    );
    // the depth has one decimal: 30.4 m is over a 30 m allowance and says so
    let far = far_from_ground(&[far_check(0, -30.4, 0.0)]);
    assert_eq!(far[0].message, "Cut 30.4 m deep; 30 m fit this ground");
    // the cut at the allowance is within it
    assert_eq!(far_from_ground(&[far_check(0, -30.0, 0.0)]).len(), 0);
}

fn wet_dip(depth_m: f64, at: (f64, f64)) -> Dip {
    Dip {
        stretch: 0,
        from_m: 100.0,
        to_m: 130.0,
        depth_m,
        over_water: true,
        at,
    }
}

#[test]
fn a_dip_over_water_that_got_no_bridge_is_reported_where_it_is() {
    let dips = [
        (wet_dip(7.6, (250.0, 40.0)), DipAction::Report),
        // a bridge or a fill is nothing to look at
        (wet_dip(9.0, (10.0, 10.0)), DipAction::Bridge),
        (wet_dip(9.0, (20.0, 20.0)), DipAction::Fill),
    ];
    let v = check_roads(
        &net(Vec::new()),
        &Profiles::default(),
        &Junctions::default(),
        &conformed(),
        &[],
        &[],
        &[],
        &[],
        &frame(),
        &dips,
    );
    let found = only(Rule::RoadOverWater, &v);
    assert_eq!(found.len(), 1, "{v:?}");
    assert_eq!(found[0].rule.id(), "road_over_water");
    assert_eq!(found[0].at, (250.0, 40.0));
    assert_eq!(
        found[0].message,
        "Road crosses water 8 m below it without a bridge; look at it"
    );
}

#[test]
fn an_overlay_is_not_a_conflict_or_a_join_without_junction() {
    use naves_core::catalog::testing::synthetic_catalog;
    use naves_core::conform::conform;
    use naves_core::features::{Feature, FeatureKind, Source};
    use naves_core::heightmap::Heightmap;
    use naves_core::junctions::find_junctions;
    use naves_core::profile::solve_profiles;
    use naves_core::roadnet::build_graph;
    use naves_core::roadplace::place_network;
    use naves_core::sideslope::side_slopes;

    let feature = |way: i64, family: Family, nodes: &[i64], points: &[(f64, f64)]| Feature {
        id: format!("osm/way/{way}/0"),
        way_id: way,
        source: Source::Osm,
        kind: FeatureKind::Road {
            service: false,
            family,
            drivable: true,
            bridge: false,
            tunnel: false,
            roundabout: false,
            layer: 0,
            use_sidepath: false,
            oneway: naves_core::features::Oneway::No,
            paving: None,
            held: false,
            plan: false,
            earthwork: true,
            link: false,
            unclassified: false,
            small_street: false,
            look: naves_core::catalog::RoadLook::Own,
        },
        points: points.to_vec(),
        nodes: nodes.to_vec(),
    };
    let graph = build_graph(&[
        feature(
            1,
            Family::City,
            &[1, 2, 3],
            &[(50.0, 200.0), (200.0, 200.0), (350.0, 200.0)],
        ),
        feature(2, Family::Mud, &[2, 4], &[(200.0, 200.0), (200.0, 350.0)]),
    ]);
    let n = place_network(&graph, &synthetic_catalog()).unwrap();
    assert_eq!(n.overlays.len(), 1);
    let hm = Heightmap {
        size: 128,
        cell_m: 3.125,
        h: vec![100.0; 128 * 128],
    };
    let junctions = find_junctions(&n, &graph, &hm);
    let profiles = solve_profiles(&n, &hm, &junctions, &side_slopes(&n, &hm)).unwrap();
    let conformed = conform(&hm, &profiles.strips, &[]).unwrap();
    let v = check_roads(
        &n,
        &profiles,
        &junctions,
        &conformed,
        &[],
        &[],
        &[],
        &[],
        &frame(),
        &[],
    );
    assert!(only(Rule::JoinWithoutJunction, &v).is_empty(), "{v:?}");
    assert!(only(Rule::RoadConflict, &v).is_empty(), "{v:?}");
}

#[test]
fn roads_that_all_end_at_a_crossing_are_still_a_join_without_junction() {
    use naves_core::catalog::testing::synthetic_catalog;
    use naves_core::features::{Feature, FeatureKind, Source};
    use naves_core::roadnet::build_graph;
    use naves_core::roadplace::place_network;

    let feature = |way: i64, family: Family, nodes: &[i64], points: &[(f64, f64)]| Feature {
        id: format!("osm/way/{way}/0"),
        way_id: way,
        source: Source::Osm,
        kind: FeatureKind::Road {
            service: false,
            family,
            drivable: true,
            bridge: false,
            tunnel: false,
            roundabout: false,
            layer: 0,
            use_sidepath: false,
            oneway: naves_core::features::Oneway::No,
            paving: None,
            held: false,
            plan: false,
            earthwork: true,
            link: false,
            unclassified: false,
            small_street: false,
            look: naves_core::catalog::RoadLook::Own,
        },
        points: points.to_vec(),
        nodes: nodes.to_vec(),
    };
    // three roads of three families end at one node: no road passes through it
    let graph = build_graph(&[
        feature(1, Family::Asf3, &[1, 2], &[(50.0, 200.0), (200.0, 200.0)]),
        feature(2, Family::City, &[3, 2], &[(200.0, 350.0), (200.0, 200.0)]),
        feature(3, Family::Mud, &[4, 2], &[(350.0, 200.0), (200.0, 200.0)]),
    ]);
    let n = place_network(&graph, &synthetic_catalog()).unwrap();
    assert_eq!(n.joins_without_junction.len(), 1);
    assert_eq!(n.overlays.len(), 0);
}

/// A junction where roads meet without a piece, at `at`, with the plane `height` over `ground`, tilting along x, of
/// the stretches `stretches`; the stretches `lower` lie under the road that runs on.
fn overlay_at(
    at: (f64, f64),
    ground: f64,
    height: f64,
    patch_m: f64,
    stretches: &[&str],
    lower: &[&str],
) -> Junction {
    Junction {
        at,
        kind: JunctionKind::Overlay,
        ground,
        height,
        rank: 3,
        patch_m,
        stretches: stretches.iter().map(|s| (*s).to_string()).collect(),
        lower: lower.iter().map(|s| (*s).to_string()).collect(),
        gradient: (0.0, 0.0),
        tilt_axis: Some((1.0, 0.0)),
        tilt_cap: 0.08,
        fixed: false,
    }
}

/// A road of the stretch `stretch` from `from` to `to`.
fn road_run(stretch: &str, index: u32, from: (f64, f64), to: (f64, f64)) -> PlacedRoad {
    let mut placed = road(index, PlacedKind::Piece, from);
    stretch.clone_into(&mut placed.slot.stretch);
    placed.end = Pose {
        x: to.0,
        y: to.1,
        heading: (to.0 - from.0).atan2(to.1 - from.1),
    };
    placed
}

/// The findings of an end under an overlay: the road "t" runs along y = 200 through the junction at `top`, the road
/// "s" comes down from the north and ends there, its joints at the heights given (the last one its end), and the
/// junction's plane is `top`.
fn end_under_overlay(top: f64, end: [f64; 2]) -> Vec<Violation> {
    end_under_overlay_with(top, end, None)
}

/// [`end_under_overlay`], with a road "u" that passes the junction 1.5 m along y at `other` metres (a road of
/// another level, a bridge over the crossing or a road on the bank above it).
fn end_under_overlay_with(top: f64, end: [f64; 2], other: Option<f64>) -> Vec<Violation> {
    let mut roads = vec![
        road_run("t", 0, (150.0, 200.0), (250.0, 200.0)),
        road_run("s", 0, (200.0, 240.0), (200.0, 200.0)),
    ];
    let mut strips = vec![
        strip(&[0], &[(150.0, 200.0, top), (250.0, 200.0, top)], &[false]),
        strip(
            &[1],
            &[(200.0, 240.0, end[0]), (200.0, 200.0, end[1])],
            &[false],
        ),
    ];
    if let Some(height) = other {
        roads.push(road_run("u", 0, (150.0, 198.5), (250.0, 198.5)));
        strips.push(strip(
            &[2],
            &[(150.0, 198.5, height), (250.0, 198.5, height)],
            &[false],
        ));
    }
    let net = PlacedNetwork {
        chains: (0..strips.len()).map(|i| vec![i]).collect(),
        roads,
        ..PlacedNetwork::default()
    };
    let profiles = Profiles {
        strips,
        ..Profiles::default()
    };
    let junctions = Junctions {
        points: vec![overlay_at(
            (200.0, 200.0),
            100.0,
            top,
            6.0,
            &["t", "s"],
            &["s"],
        )],
        ..Junctions::default()
    };
    check_roads(
        &net,
        &profiles,
        &junctions,
        &conformed(),
        &[],
        &[],
        &[],
        &[],
        &frame(),
        &[],
    )
}

/// The findings of an end under an overlay that the road "s" ends with its family's cap: the road "t" runs along
/// y = 200 through the junction at `top`, "s" comes down from the north with a piece to `join` and its cap from there
/// to `faded` (each point its position and height), and the junction's plane is `top`.
fn end_under_cap_at(top: f64, join: (f64, f64, f64), faded: (f64, f64, f64)) -> Vec<Violation> {
    let piece = road_run("s", 0, (200.0, 240.0), (join.0, join.1));
    let mut cap = road_run("s", u32::MAX, (join.0, join.1), (faded.0, faded.1));
    cap.kind = PlacedKind::EndCap;
    let roads = vec![road_run("t", 0, (150.0, 200.0), (250.0, 200.0)), piece, cap];
    let strips = vec![
        strip(&[0], &[(150.0, 200.0, top), (250.0, 200.0, top)], &[false]),
        strip(
            &[1, 2],
            &[
                (200.0, 240.0, join.2),
                (join.0, join.1, join.2),
                (faded.0, faded.1, faded.2),
            ],
            &[false, false],
        ),
    ];
    let net = PlacedNetwork {
        chains: (0..strips.len()).map(|i| vec![i]).collect(),
        roads,
        ..PlacedNetwork::default()
    };
    let profiles = Profiles {
        strips,
        ..Profiles::default()
    };
    let junctions = Junctions {
        points: vec![overlay_at(
            (200.0, 200.0),
            100.0,
            top,
            6.0,
            &["t", "s"],
            &["s"],
        )],
        ..Junctions::default()
    };
    check_roads(
        &net,
        &profiles,
        &junctions,
        &conformed(),
        &[],
        &[],
        &[],
        &[],
        &frame(),
        &[],
    )
}

#[test]
fn a_cap_that_continues_the_road_under_the_road_it_ends_on_is_no_end_above_it() {
    // the cap's opaque edge lies inside the band of the road that runs on, continuing the road onto it, and its
    // visible line lies 2 m from that road's centre line, 5 cm under it: as the maps have it, nothing to report
    let found = end_under_cap_at(100.0, (200.0, 203.5, 99.95), (200.0, 197.25, 99.95));
    assert!(only(Rule::OverlayEndAbove, &found).is_empty(), "{found:?}");
}

#[test]
fn only_the_line_that_places_a_cap_is_judged_for_its_height() {
    // the cap's opaque edge lies 0.6 m above the road that runs on, which is not what is judged; its visible line
    // lies 0.22 m under that road, as the height solve aims at, so nothing is reported
    let found = end_under_cap_at(100.0, (200.0, 203.5, 100.6), (200.0, 197.25, 98.0));
    assert!(only(Rule::OverlayEndAbove, &found).is_empty(), "{found:?}");
}

#[test]
fn the_visible_line_of_a_cap_that_rises_through_the_road_is_reported() {
    // the cap's visible line (1.96 m along it, an Asf3 cap) lies 2 m from the centre line of the road that runs on,
    // inside its 3.5 m half width, and its surface rises from the opaque edge to the faded one: read where the road
    // is still visible, it lies 0.56 m above the road that runs on
    let found = end_under_cap_at(100.0, (200.0, 203.0, 100.58), (200.0, 196.75, 100.52));
    let ours: Vec<&Violation> = only(Rule::OverlayEndAbove, &found);
    assert_eq!(ours.len(), 1, "{found:?}");
    assert_eq!(
        ours[0].message,
        "The end cap of road s lies 0.56 m above road t that runs on over it"
    );
    assert!(
        (ours[0].at.0 - 200.0).abs() < 1e-9 && (ours[0].at.1 - 201.04).abs() < 1e-2,
        "{:?}",
        ours[0].at
    );
}

#[test]
fn an_end_under_an_overlay_that_rises_through_the_road_is_reported() {
    // where the road that ends leaves the band of the road that runs on, 6 m from the junction, it is still 0.58 m
    // above it: its end at (200, 200) is 0.4 m above the road that runs on, and its approach climbs from there
    let found = end_under_overlay(100.0, [101.6, 100.4]);
    let ours: Vec<&Violation> = only(Rule::OverlayEndAbove, &found);
    assert_eq!(ours.len(), 1, "{found:?}");
    assert_eq!(ours[0].rule.id(), "overlay_end_above");
    assert!(
        (ours[0].at.0 - 200.0).abs() < 1e-6 && (ours[0].at.1 - 206.0).abs() < 1e-6,
        "{:?}",
        ours[0].at
    );
    assert_eq!(
        ours[0].message,
        "The end of road s lies 0.58 m above road t that runs on over it"
    );
}

#[test]
fn an_end_under_an_overlay_that_lies_too_high_under_it_is_reported() {
    // the road that ends is under the road that runs on, but only 1 cm where it leaves the band, not the 5 cm that
    // hides its end; its own end is 5 cm under, as it should be
    let found = end_under_overlay(100.0, [100.2167, 99.95]);
    let ours: Vec<&Violation> = only(Rule::OverlayEndAbove, &found);
    assert_eq!(ours.len(), 1, "{found:?}");
    assert_eq!(
        ours[0].message,
        "The end of road s lies 0.01 m under road t that runs on over it, 0.05 m is wanted"
    );
}

#[test]
fn a_road_of_another_level_beside_the_crossing_is_not_the_road_that_runs_on() {
    // the only other road at the junction is a bridge 2.5 m below the plane (the ending road ends at the plane,
    // held there): it is not the road this end goes under, and nothing is reported
    let found = end_under_overlay_with(100.0, [100.0, 99.95], Some(97.5));
    assert!(only(Rule::OverlayEndAbove, &found).is_empty(), "{found:?}");
    // a road at the plane is the one, and an end above it is reported
    let found = end_under_overlay_with(100.0, [101.6, 100.4], Some(100.0));
    assert_eq!(only(Rule::OverlayEndAbove, &found).len(), 1, "{found:?}");
}

#[test]
fn an_end_that_lies_under_the_road_it_ends_under_is_not_reported() {
    // 5 cm under the road that runs on where it leaves its band: what the height solve aims at, nothing to report
    let found = end_under_overlay(100.0, [100.0, 99.95]);
    assert!(only(Rule::OverlayEndAbove, &found).is_empty(), "{found:?}");
}

#[test]
fn an_end_short_of_its_road_is_a_road_gap() {
    let mut net = PlacedNetwork::default();
    net.gaps.push(RoadGap {
        stretch: "2:2-4".to_string(),
        at: (500.0, 400.0),
        gap_m: 17.54,
        heading_error_deg: 0.0,
        nothing_placed: false,
        short_of_road: true,
    });
    let found = run(&net, &Profiles::default(), &conformed(), &[], &[], &[], &[]);
    let ours: Vec<&Violation> = only(Rule::RoadGap, &found);
    assert_eq!(ours.len(), 1, "{found:?}");
    assert_eq!(
        ours[0].message,
        "The end of road 2:2-4 does not reach the road it ends under: 17.5 m short"
    );
    assert_eq!(only(Rule::OverlayEndShows, &found).len(), 0);
}

#[test]
fn an_end_that_shows_is_reported() {
    let mut net = PlacedNetwork::default();
    net.ends_showing.push(EndShowing {
        stretch: "2:2-4".to_string(),
        at: (500.0, 400.0),
        shows_m: 0.84,
        angle_deg: 20.4,
    });
    let found = run(&net, &Profiles::default(), &conformed(), &[], &[], &[], &[]);
    let ours: Vec<&Violation> = only(Rule::OverlayEndShows, &found);
    assert_eq!(ours.len(), 1, "{found:?}");
    assert_eq!(ours[0].at, (500.0, 400.0));
    assert_eq!(
        ours[0].message,
        "The end of road 2:2-4 shows 0.8 m beyond the edge of the road it ends under: they meet at 20 degrees"
    );
}

#[test]
#[expect(
    clippy::approx_constant,
    reason = "the bends of the fixtures read as they do in the message, 3.14 is no pi here"
)]
fn a_refused_junction_piece_is_reported_with_both_angles() {
    let mut net = PlacedNetwork::default();
    net.junctions_refused.push(JunctionRefused {
        at: (500.0, 400.0),
        model: "kr_t_city_city.p3d".to_string(),
        through: "1:1-2".to_string(),
        sides: vec!["2:2-4".to_string()],
        angles: JunctionAngles {
            bend_deg: 3.14,
            arm_deg: vec![47.04],
        },
    });
    net.junctions_refused.push(JunctionRefused {
        at: (600.0, 400.0),
        model: "kr_x_city_city.p3d".to_string(),
        through: "1:2-3".to_string(),
        sides: vec!["5:3-6".to_string(), "5:3-7".to_string()],
        angles: JunctionAngles {
            bend_deg: 10.1,
            arm_deg: vec![20.8, 55.6],
        },
    });
    let found = run(&net, &Profiles::default(), &conformed(), &[], &[], &[], &[]);
    let ours: Vec<&Violation> = only(Rule::JunctionAngleOverlaid, &found);
    assert_eq!(ours.len(), 2, "{found:?}");
    assert_eq!(ours[0].at, (500.0, 400.0));
    assert_eq!(
        ours[0].message,
        "No junction piece (kr_t_city_city.p3d) where 2:2-4 meets 1:1-2: it leaves at 47.0 degrees (a piece fits 70 to 110) and the through road bends by 3.1 degrees (a piece fits less than 10). The roads are overlaid."
    );
    assert_eq!(
        ours[1].message,
        "No junction piece (kr_x_city_city.p3d) where 5:3-6 and 5:3-7 cross 1:2-3: they leave at 20.8 and 55.6 degrees (a piece fits 70 to 110) and the through road bends by 10.1 degrees (a piece fits less than 10). The roads are overlaid."
    );
}

#[test]
fn a_bridge_over_a_rail_that_misses_its_clearance_is_a_rail_clearance_finding() {
    use naves_core::profile::Clearance;
    let profiles = Profiles {
        clearances: vec![
            Clearance {
                at: (10.0, 20.0),
                reached: 4.6,
                wanted: 5.5,
                rail: true,
            },
            Clearance {
                at: (30.0, 40.0),
                reached: 5.5,
                wanted: 5.5,
                rail: true,
            },
        ],
        ..Profiles::default()
    };
    let v = run(&net(vec![]), &profiles, &conformed(), &[], &[], &[], &[]);
    assert_eq!(only(Rule::BridgeClearance, &v).len(), 0);
    let found = only(Rule::RailClearance, &v);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].at, (10.0, 20.0));
    assert!(found[0].message.contains("4.6 m"), "{}", found[0].message);
    assert!(found[0].message.contains("5.5 m"), "{}", found[0].message);
}

#[test]
fn a_bridge_that_misses_its_clearance_is_a_finding_that_names_what_was_reached() {
    use naves_core::profile::Clearance;
    let profiles = Profiles {
        clearances: vec![
            Clearance {
                at: (10.0, 20.0),
                reached: 3.2,
                wanted: 4.5,
                rail: false,
            },
            Clearance {
                at: (30.0, 40.0),
                reached: 4.48,
                wanted: 4.5,
                rail: false,
            },
        ],
        ..Profiles::default()
    };
    let v = run(&net(vec![]), &profiles, &conformed(), &[], &[], &[], &[]);
    let found = only(Rule::BridgeClearance, &v);
    // 4.48 m is within the tolerance of 4.5 m
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].at, (10.0, 20.0));
    assert!(found[0].message.contains("3.2 m"), "{}", found[0].message);
    assert!(found[0].message.contains("4.5 m"), "{}", found[0].message);
}

#[test]
fn a_conflict_that_the_cut_under_a_bridge_causes_names_the_bridge() {
    let mut c = conformed();
    c.conflicts.push(RoadConflict {
        at: (10.0, 20.0),
        height_difference_m: 11.1,
        bridge: true,
        held: false,
        lot: false,
        water: false,
        rail: false,
    });
    c.conflicts.push(RoadConflict {
        at: (30.0, 40.0),
        height_difference_m: 2.0,
        bridge: false,
        held: false,
        lot: false,
        water: false,
        rail: false,
    });
    let v = run(&net(vec![]), &Profiles::default(), &c, &[], &[], &[], &[]);
    let found = only(Rule::RoadConflict, &v);
    assert_eq!(found.len(), 2, "{v:?}");
    assert!(
        found[0].message.contains("bridge") && found[0].message.contains("11.1 m"),
        "{}",
        found[0].message
    );
    assert!(
        found[1]
            .message
            .starts_with("Two roads want heights 2.0 m apart"),
        "{}",
        found[1].message
    );
}

/// A strip of the roads `slots` with its joints, bridge flags and half width 3.5.
fn strip(slots: &[usize], joints: &[(f64, f64, f64)], bridge: &[bool]) -> RoadStrip {
    RoadStrip {
        slots: slots.to_vec(),
        joints: joints.to_vec(),
        bridge: bridge.to_vec(),
        junction: Vec::new(),
        side_slope: Vec::new(),
        half_width: 3.5,
        rank: 3,
    }
}

/// A junction of roads that meet without a piece, at `at`, at `height`, of the stretches `stretches`.
fn join(at: (f64, f64), height: f64, stretches: &[&str]) -> Junction {
    Junction {
        at,
        kind: JunctionKind::Join,
        ground: height,
        height,
        rank: 3,
        patch_m: 3.0,
        stretches: stretches.iter().map(|s| (*s).to_string()).collect(),
        lower: std::collections::BTreeSet::new(),
        gradient: (0.0, 0.0),
        tilt_axis: None,
        tilt_cap: 0.0,
        fixed: false,
    }
}

/// The findings `bridge_end_step` of one deck, the road "s" from (100, 100) to (100, 125) at `deck`, with these
/// junctions and these other strips (each a road from the given joints).
fn end_steps(
    deck: f64,
    junctions: Vec<Junction>,
    others: &[[(f64, f64, f64); 2]],
) -> Vec<Violation> {
    end_steps_of(25.0, deck, junctions, others)
}

/// [`end_steps`] with the deck `length` metres long.
fn end_steps_of(
    length: f64,
    deck: f64,
    junctions: Vec<Junction>,
    others: &[[(f64, f64, f64); 2]],
) -> Vec<Violation> {
    let mut first = road(0, PlacedKind::Bridge, (100.0, 100.0));
    first.end.y = 100.0 + length;
    let mut roads = vec![first];
    let mut strips = vec![strip(
        &[0],
        &[(100.0, 100.0, deck), (100.0, 100.0 + length, deck)],
        &[true],
    )];
    for (i, joints) in others.iter().enumerate() {
        let mut other = road(
            1 + u32::try_from(i).unwrap(),
            PlacedKind::Piece,
            (joints[0].0, joints[0].1),
        );
        "t".clone_into(&mut other.slot.stretch);
        roads.push(other);
        strips.push(strip(&[roads.len() - 1], joints, &[false]));
    }
    let n = net(roads);
    let profiles = Profiles {
        strips,
        ..Profiles::default()
    };
    let junctions = Junctions {
        points: junctions,
        ..Junctions::default()
    };
    let v = check_roads(
        &n,
        &profiles,
        &junctions,
        &conformed(),
        &[],
        &[],
        &[],
        &[],
        &frame(),
        &[],
    );
    v.into_iter()
        .filter(|v| v.rule == Rule::BridgeEndStep)
        .collect()
}

#[test]
fn a_deck_that_ends_1_2_m_off_the_junction_it_joins_is_a_finding_with_the_step_and_the_junction() {
    let found = end_steps(105.0, vec![join((100.0, 126.0), 106.2, &["s"])], &[]);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].at, (100.0, 125.0));
    assert!(
        found[0].message.contains("bridge s")
            && found[0].message.contains("1.2 m")
            && found[0].message.contains("junction at (100, 126)"),
        "{}",
        found[0].message
    );
}

#[test]
fn a_step_under_the_tolerance_is_no_finding() {
    for step in [0.0, 0.3, -0.4, 0.5] {
        let found = end_steps(105.0, vec![join((100.0, 125.0), 105.0 + step, &["s"])], &[]);
        assert!(found.is_empty(), "{step}: {found:?}");
    }
    let found = end_steps(105.0, vec![join((100.0, 125.0), 105.6, &["s"])], &[]);
    assert_eq!(found.len(), 1, "{found:?}");
}

#[test]
fn a_junction_that_is_not_the_bridges_or_is_out_of_reach_is_no_step() {
    // 1.2 m off, but the junction belongs to other roads; or the right roads but 10 m away
    let foreign = end_steps(105.0, vec![join((100.0, 126.0), 106.2, &["other"])], &[]);
    assert_eq!(foreign, Vec::new());
    let far = end_steps(105.0, vec![join((100.0, 135.0), 106.2, &["s"])], &[]);
    assert_eq!(far, Vec::new());
}

#[test]
fn a_road_that_ends_at_the_deck_end_at_another_height_is_a_finding_that_names_the_road() {
    let found = end_steps(
        105.0,
        Vec::new(),
        &[[(100.0, 125.5, 107.0), (100.0, 150.0, 107.0)]],
    );
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found[0].message.contains("2.0 m") && found[0].message.contains("road t"),
        "{}",
        found[0].message
    );
    // 30 m away it is not the deck's neighbour
    let far = end_steps(
        105.0,
        Vec::new(),
        &[[(100.0, 155.0, 107.0), (100.0, 180.0, 107.0)]],
    );
    assert_eq!(far, Vec::new());
}

#[test]
fn a_deck_between_two_junctions_at_different_heights_reports_the_end_that_has_the_step() {
    let found = end_steps(
        105.0,
        vec![
            join((100.0, 100.0), 105.0, &["s"]),
            join((100.0, 125.0), 110.0, &["s"]),
        ],
        &[],
    );
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].at, (100.0, 125.0));
    assert!(found[0].message.contains("5.0 m"), "{}", found[0].message);
}

#[test]
fn heights_that_are_not_numbers_make_no_end_step() {
    for (deck, other) in [(f64::NAN, 105.0), (105.0, f64::NAN), (f64::INFINITY, 105.0)] {
        let found = end_steps(
            deck,
            vec![join((100.0, 126.0), other, &["s"])],
            &[[(100.0, 125.0, other), (100.0, 150.0, 105.0)]],
        );
        assert!(found.is_empty(), "{deck} {other}: {found:?}");
    }
}

#[test]
fn a_short_decks_far_end_is_not_compared_with_the_junction_at_its_near_end() {
    // a 6 m deck with a junction at its far end 3 m up: the near end is 6 m from it, within the reach, but the
    // junction is nearer the other end
    let found = end_steps_of(6.0, 105.0, vec![join((100.0, 106.0), 108.0, &["s"])], &[]);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].at, (100.0, 106.0));
}

/// A chain of three roads "s": a piece, the bridge from (100, 100) to (100, 125), a piece, the strip through
/// `joints`, and the end steps of it over the tolerance with `junctions`.
fn chain_steps(
    joints: &[(f64, f64, f64)],
    junctions: Vec<Junction>,
) -> Vec<naves_core::validate::EndStep> {
    let mut roads = vec![
        road(0, PlacedKind::Piece, (100.0, 75.0)),
        road(1, PlacedKind::Bridge, (100.0, 100.0)),
        road(2, PlacedKind::Piece, (100.0, 125.0)),
    ];
    for r in &mut roads {
        "s".clone_into(&mut r.slot.stretch);
    }
    let n = net(roads);
    let profiles = Profiles {
        strips: vec![strip(&[0, 1, 2], joints, &[false, true, false])],
        ..Profiles::default()
    };
    let junctions = Junctions {
        points: junctions,
        ..Junctions::default()
    };
    naves_core::validate::bridge_end_steps(&n, &profiles, &junctions)
        .into_iter()
        .filter(|e| e.step.abs() > naves_core::validate::END_STEP_TOL_M)
        .collect()
}

/// The chain's joints with the strip at `h` beyond the deck, plus `extra` joints in between.
fn flat_chain(h: f64, extra: &[(f64, f64, f64)]) -> Vec<(f64, f64, f64)> {
    let mut joints = vec![
        (100.0, 75.0, 105.0),
        (100.0, 100.0, 105.0),
        (100.0, 125.0, 105.0),
    ];
    joints.extend_from_slice(extra);
    joints.push((100.0, 150.0, h));
    joints
}

#[test]
fn a_deck_inside_a_chain_is_compared_within_the_junctions_patch() {
    // the deck is the middle of three roads: held to a junction within its patch (3 m)
    let steps = chain_steps(
        &flat_chain(105.0, &[]),
        vec![join((100.0, 128.0), 107.0, &["s"])],
    );
    assert_eq!(steps.len(), 1, "{steps:?}");
    // a junction 15 m away is beyond the patch, and the strip that runs through its patch is compared with its
    // plane (the height solve may have given the hold up); one 65 m away is out of reach altogether
    let steps = chain_steps(
        &flat_chain(105.0, &[]),
        vec![join((100.0, 140.0), 107.0, &["s"])],
    );
    assert_eq!(steps.len(), 1, "{steps:?}");
    assert!((steps[0].step - 2.0).abs() < 1e-6, "{steps:?}");
    let steps = chain_steps(
        &flat_chain(105.0, &[]),
        vec![join((100.0, 190.0), 107.0, &["s"])],
    );
    assert_eq!(steps, Vec::new());
}

#[test]
fn a_deck_inside_a_chain_whose_strip_enters_the_junction_beyond_the_patch_off_its_plane_is_a_step()
{
    // the junction lies 6 m from the deck end, 3 m beyond its patch, and the strip passes through it 2 m below
    // the plane, held to nothing there: the break the deck's own joint does not show
    let steps = chain_steps(
        &flat_chain(105.0, &[]),
        vec![join((100.0, 131.0), 107.0, &["s"])],
    );
    assert_eq!(steps.len(), 1, "{steps:?}");
    assert_eq!(steps[0].end, 1);
    assert!((steps[0].step - 2.0).abs() < 1e-6, "{steps:?}");
    assert!(
        steps[0].what.contains("junction at (100, 131)"),
        "{steps:?}"
    );
}

#[test]
fn the_strip_is_read_backwards_at_the_first_end_of_a_deck_and_over_a_joint_that_repeats() {
    // the junction 6 m before the deck's first end, the strip 2 m under its plane there
    let steps = chain_steps(
        &flat_chain(105.0, &[]),
        vec![join((100.0, 94.0), 107.0, &["s"])],
    );
    assert_eq!(steps.len(), 1, "{steps:?}");
    assert_eq!(steps[0].end, 0);
    assert!((steps[0].step - 2.0).abs() < 1e-6, "{steps:?}");
    // a joint twice at one place (a segment without length) changes nothing
    let joints = flat_chain(105.0, &[(100.0, 125.0, 105.0)]);
    let steps = chain_steps(&joints, vec![join((100.0, 131.0), 107.0, &["s"])]);
    assert_eq!(steps.len(), 1, "{steps:?}");
    // the strip ends 4 m from the junction, outside its patch: it does not run through it, nothing to compare
    let ends = [
        (100.0, 75.0, 105.0),
        (100.0, 100.0, 105.0),
        (100.0, 125.0, 105.0),
        (100.0, 127.0, 105.0),
    ];
    let steps = chain_steps(&ends, vec![join((100.0, 131.0), 107.0, &["s"])]);
    assert_eq!(steps, Vec::new());
}

#[test]
fn a_strip_that_is_on_the_junctions_plane_where_it_enters_the_patch_is_no_step_however_it_ramps_before()
 {
    // a ramp of 1 m in 3 m from the deck to the edge of the patch (road_grade's business), then on the plane
    let joints = flat_chain(106.0, &[(100.0, 128.0, 106.0)]);
    let steps = chain_steps(&joints, vec![join((100.0, 131.0), 106.0, &["s"])]);
    assert_eq!(steps, Vec::new());
}

#[test]
fn a_junction_plane_extrapolated_beyond_its_patch_is_no_step() {
    // the plane rises 0.5 m per metre: 3 m below the junction it would be 1.5 m under the junction's height, and the
    // strip is on it (105.5 m) where it enters the patch, 3 m after the deck's end
    let mut j = join((100.0, 131.0), 107.0, &["s"]);
    j.gradient = (0.0, 0.5);
    let joints = flat_chain(107.0, &[(100.0, 128.0, 105.5)]);
    let steps = chain_steps(&joints, vec![j]);
    assert_eq!(steps, Vec::new());
}

#[test]
fn a_strip_that_is_on_the_plane_only_at_the_middle_of_a_patch_next_to_the_deck_is_a_step_at_its_edge()
 {
    // the patch (3 m) starts 3 m after the deck's end, so no joint fits between them and the solve ties the strip to
    // the plane where it enters the patch; the strip climbs from 105 m to the plane (107 m) at the junction's centre,
    // so it is 1 m under the plane at the patch's edge, where the step is measured (at the closest approach, the
    // centre, it would be none)
    let joints = flat_chain(107.0, &[(100.0, 131.0, 107.0)]);
    let steps = chain_steps(&joints, vec![join((100.0, 131.0), 107.0, &["s"])]);
    assert_eq!(steps.len(), 1, "{steps:?}");
    assert!((steps[0].step - 1.0).abs() < 1e-6, "{steps:?}");
}

#[test]
fn the_step_is_measured_at_the_patch_edge_over_several_joints_and_further_out_at_the_closest_approach()
 {
    // joints before the patch's edge do not change where it is: 105 m at 125 and 127, the patch (3 m around 131)
    // starts at 128, on the way from 127 (105 m) to 129 (107 m): 106 m there, 1 m under the plane
    let joints = flat_chain(107.0, &[(100.0, 127.0, 105.0), (100.0, 129.0, 107.0)]);
    let steps = chain_steps(&joints, vec![join((100.0, 131.0), 107.0, &["s"])]);
    assert_eq!(steps.len(), 1, "{steps:?}");
    assert!((steps[0].step - 1.0).abs() < 1e-6, "{steps:?}");
    // a patch that starts 5 m after the deck's end (a joint fits there) is compared where the strip passes nearest
    // the junction, as before: the strip is 105 m to 129 and then rises to 107 m at 150, 105.38 m at 133
    let joints = flat_chain(107.0, &[(100.0, 127.0, 105.0), (100.0, 129.0, 105.0)]);
    let steps = chain_steps(&joints, vec![join((100.0, 133.0), 107.0, &["s"])]);
    assert_eq!(steps.len(), 1, "{steps:?}");
    assert!(
        (steps[0].step - (107.0 - (105.0 + 2.0 * 4.0 / 21.0))).abs() < 1e-6,
        "{steps:?}"
    );
}

#[test]
fn a_deck_with_both_ends_in_one_patch_is_compared_at_both_ends() {
    // a 2 m deck with a junction between its ends, 1 m from each: neither end is "nearer"
    let found = end_steps_of(2.0, 105.0, vec![join((100.0, 101.0), 107.0, &["s"])], &[]);
    assert_eq!(found.len(), 2, "{found:?}");
}

#[test]
fn a_grade_break_in_a_ramp_zone_is_worded_as_a_change_of_grade() {
    let profiles = Profiles {
        excesses: vec![GradeExcess {
            at: (5.0, 6.0),
            kind: GradeExcessKind::GradeBreak,
            grade: 0.14,
            limit: 0.10,
        }],
        ..Profiles::default()
    };
    let v = run(&net(vec![]), &profiles, &conformed(), &[], &[], &[], &[]);
    let found = only(Rule::RoadGrade, &v);
    assert_eq!(found.len(), 1);
    assert_eq!(
        found[0].message,
        "The grade changes by 14 % at one point, the most a vehicle takes there is 10 %"
    );
}

#[test]
fn the_water_test_follows_the_rule_of_road_in_water() {
    let mut holed = lake();
    // a hole around the centre of the lake (about 110 m across)
    holed.holes = vec![vec![
        (47.5495, 12.9735),
        (47.5495, 12.9765),
        (47.5505, 12.9765),
        (47.5505, 12.9735),
        (47.5495, 12.9735),
    ]];
    let mut town = lake();
    town.priority = 1;
    // a ring that cannot be projected is left out, not a reason to lose the others
    let mut broken = lake();
    broken.outer = vec![(f64::NAN, 12.97), (47.55, 12.98), (47.56, 12.97)];
    let frame = frame();
    let in_lake = water_test(&[lake(), town.clone(), broken], &frame);
    assert!(in_lake((250.0, 250.0)), "the middle of the lake");
    assert!(!in_lake((50.0, 50.0)), "dry land");
    // built-up ground (priority 1) is no water
    assert!(!water_test(&[town], &frame)((250.0, 250.0)));
    // holes are no water
    let with_hole = water_test(&[holed], &frame);
    assert!(!with_hole((250.0, 250.0)), "inside the hole");
    // the map is half the size of the real ground: 80 map metres from the centre is within the lake
    assert!(with_hole((250.0 + 80.0, 250.0)), "between hole and shore");
}

#[test]
fn the_edit_rules_have_their_ids() {
    use naves_core::edits::{EditIssue, EditReport, ElementId};
    use naves_core::heightmap::MapGeo;
    use naves_core::project::Project;
    use naves_core::validate::edit_violations;

    assert_eq!(Rule::EditBroken.id(), "edit_broken");
    assert_eq!(Rule::EditOriginalChanged.id(), "edit_original_changed");
    assert_eq!(Rule::EditOutsideMap.id(), "edit_outside_map");

    let frame = MapGeo::new(&Project::new("E", 47.55, 12.975, 1000.0)).unwrap();
    let centre = (47.55, 12.975);
    let report = EditReport {
        applied: 1,
        issues: vec![
            (
                EditIssue::Broken {
                    way: ElementId::User(3),
                    node: ElementId::Osm(77),
                },
                centre,
            ),
            (
                EditIssue::OriginalChanged {
                    way: ElementId::Osm(8421),
                },
                centre,
            ),
            (
                EditIssue::OriginalGone {
                    way: ElementId::Osm(9),
                },
                (f64::NAN, 0.0),
            ),
        ],
    };
    let outside = [(ElementId::User(4), (47.60, 12.975))];
    let found = edit_violations(
        &report,
        &outside,
        &naves_core::edits::TerrainReport::default(),
        &frame,
    );
    assert_eq!(found.len(), 4);
    assert_eq!(found[0].rule, Rule::EditBroken);
    assert!(found[0].message.contains("way u3"), "{}", found[0].message);
    assert!(found[0].message.contains("77"), "{}", found[0].message);
    assert!(
        (found[0].at.0 - 250.0).abs() < 1.0 && (found[0].at.1 - 250.0).abs() < 1.0,
        "{:?}",
        found[0].at
    );
    assert_eq!(found[1].rule, Rule::EditOriginalChanged);
    assert!(found[1].message.contains("way 8421"));
    assert!(
        found[1]
            .message
            .contains("the OSM original changed since the edit; the edit is applied")
    );
    assert_eq!(found[2].rule, Rule::EditOriginalChanged);
    assert_eq!(found[2].at, (0.0, 0.0));
    assert!(found[2].message.contains("cannot be projected"));
    assert_eq!(found[3].rule, Rule::EditOutsideMap);
    assert!(found[3].message.contains("way u4"));
    assert!(found[3].at.1 > 1000.0, "{:?}", found[3].at);
}

#[test]
fn a_conflict_with_hand_shaped_ground_says_so() {
    let mut c = conformed();
    c.conflicts.push(RoadConflict {
        at: (10.0, 20.0),
        height_difference_m: 3.04,
        bridge: false,
        held: true,
        lot: false,
        water: false,
        rail: false,
    });
    let v = run(&net(vec![]), &Profiles::default(), &c, &[], &[], &[], &[]);
    let found = only(Rule::RoadConflict, &v);
    assert_eq!(
        found[0].message,
        "A road meets ground you shaped by hand 3.0 m away from its height here"
    );
}

#[test]
fn a_conflict_with_the_water_s_bed_says_so_and_is_the_water_s_finding() {
    // A railway that parts from the bed the water dug is the water's finding, never "ground you shaped by hand".
    // A road is none by its design height: the build measures the water that lies on it.
    let mut c = conformed();
    c.conflicts.push(RoadConflict {
        at: (10.0, 20.0),
        height_difference_m: 1.24,
        bridge: false,
        held: true,
        lot: false,
        water: true,
        rail: false,
    });
    let v = run(&net(vec![]), &Profiles::default(), &c, &[], &[], &[], &[]);
    assert!(v.is_empty(), "{v:?}");
    let mut c = conformed();
    c.conflicts.push(RoadConflict {
        at: (30.0, 40.0),
        height_difference_m: 8.6,
        bridge: false,
        held: true,
        lot: false,
        water: true,
        rail: true,
    });
    let v = run(&net(vec![]), &Profiles::default(), &c, &[], &[], &[], &[]);
    let found = only(Rule::RailInWater, &v);
    assert_eq!(found.len(), 1, "{v:?}");
    assert!(found[0].message.contains("railway"), "{}", found[0].message);
    assert!(
        !found[0].message.contains("by hand"),
        "{}",
        found[0].message
    );
}

#[test]
fn a_lot_over_hand_shaped_ground_says_so() {
    let mut c = conformed();
    c.conflicts.push(RoadConflict {
        at: (10.0, 20.0),
        height_difference_m: 2.04,
        bridge: false,
        held: true,
        lot: true,
        water: false,
        rail: false,
    });
    let v = run(&net(vec![]), &Profiles::default(), &c, &[], &[], &[], &[]);
    let found = only(Rule::RoadConflict, &v);
    assert_eq!(found.len(), 1, "{v:?}");
    assert_eq!(
        found[0].message,
        "A lot meets ground you shaped by hand 2.0 m away from its height here"
    );
}

#[test]
fn a_levelled_crossing_is_reported_where_the_two_roads_meet() {
    // a bridge that stood less than LEVEL_MAX_M above the road below it is plain road there and the two roads meet in
    // a crossing: the finding names both stretches and the height at the crossing
    let mut n = net(vec![road(0, PlacedKind::Piece, (10.0, 20.0))]);
    n.levelled.push(Levelled {
        bridge: "5:1-2".to_string(),
        road: "7:3-4".to_string(),
        at: (10.0, 20.0),
        height_m: 3.4,
        line: None,
        pieces: Vec::new(),
    });
    let v = run(&n, &Profiles::default(), &conformed(), &[], &[], &[], &[]);
    let found = only(Rule::BridgeLevelled, &v);
    assert_eq!(found.len(), 1, "{v:?}");
    assert_eq!(
        found[0].message,
        "Bridge 5:1-2 stood 3.4 m above the road 7:3-4 below it: the two meet in a level crossing"
    );
    assert_eq!(found[0].at, (10.0, 20.0));
}

#[test]
fn a_culvert_bridge_is_reported_at_its_crossing() {
    culvert_report(1.0, "");
}

#[test]
fn a_scaled_culvert_pipe_is_named_in_the_report() {
    culvert_report(0.8, " at scale 0.80");
}

#[test]
fn a_culvert_bridge_without_pipes_is_reported_as_a_fill_on_the_ground() {
    let v = culvert_violations_of(Vec::new());
    let found = only(Rule::BridgeCulverted, &v);
    assert_eq!(found.len(), 1, "{v:?}");
    assert_eq!(
        found[0].message,
        "Bridge 5:1-2 stood too low above the stream for a pipe to show: built as a fill, the road crosses the stream on the ground without a pipe"
    );
    assert_eq!(found[0].at, (1.0, 2.0));
}

#[expect(clippy::indexing_slicing, reason = "a test helper")]
fn culvert_report(scale: f64, suffix: &str) {
    let v = culvert_violations_of(vec![CulvertCrossing {
        kind: WaterKind::Stream,
        at: (10.0, 20.0),
        heading: (0.0, 1.0),
        ground: 100.0,
        height: 4.0,
        scale,
        bottom: 100.0,
        count: 5,
    }]);
    let found = only(Rule::BridgeCulverted, &v);
    assert_eq!(found.len(), 1, "{v:?}");
    assert_eq!(
        found[0].message,
        format!(
            "Bridge 5:1-2 stood 4.0 m above the stream: built as a fill with 5 culvert pipes{suffix}"
        )
    );
    assert_eq!(found[0].at, (10.0, 20.0));
}

/// The violations of a net with one culvert bridge, middle at (1, 2), with `crossings`.
fn culvert_violations_of(crossings: Vec<CulvertCrossing>) -> Vec<Violation> {
    let n = culvert_net(crossings);
    run(&n, &Profiles::default(), &conformed(), &[], &[], &[], &[])
}

/// The net of [`culvert_violations_of`].
fn culvert_net(crossings: Vec<CulvertCrossing>) -> PlacedNetwork {
    use naves_core::bridgekind::{BridgeFit, BridgeKind, Lead, RoomEnd};
    use naves_core::catalog::Pipe;
    let mut n = net(vec![]);
    n.bridge_fits = vec![BridgeFit {
        added: false,
        stretches: vec!["5:1-2".to_string()],
        stretch: "5:1-2".to_string(),
        at: (1.0, 2.0),
        family: Family::Asf1,
        length: 20.0,
        own_turn_deg: 0.0,
        kind: BridgeKind::Culvert {
            crossings,
            pipe: Pipe {
                model: "pipe.p3d".to_string(),
                length: 3.0,
                diameter: 2.5,
                axis_x: false,
                bottom: -1.25,
            },
        },
        part_length: 0.0,
        grown: (0.0, 0.0),
        part_start: 0.0,
        lead: (Lead::Unbuilt, Lead::Unbuilt),
        turn_deg: (0.0, 0.0),
        room: (0.0, 0.0),
        room_end: (RoomEnd::Junction, RoomEnd::Junction),
        fallback: Vec::new(),
        slid: 0.0,
        below: Vec::new(),
        on_embankment: true,
        line: None,
    }];
    n
}

#[test]
fn a_culvert_fill_that_gets_no_pipe_says_so() {
    let n = culvert_net(vec![CulvertCrossing {
        kind: WaterKind::Stream,
        at: (10.0, 20.0),
        heading: (0.0, 1.0),
        ground: 100.0,
        height: 1.0,
        scale: 0.76,
        bottom: 100.0,
        count: 4,
    }]);
    let found = culvert_violations(&n, &[], &[]);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(
        found[0].message,
        "Bridge 5:1-2 stood 1.0 m above the stream: built as a fill; the road as built lies too low over the stream for a pipe to show, so no pipe is laid"
    );
    assert_eq!(found[0].at, (10.0, 20.0));
    // the pipes that were laid are the ones told
    let pipes = naves_core::culvert::pipe_objects(&n.bridge_fits, &|_| 110.0);
    let found = culvert_violations(&n, &pipes, &[]);
    assert_eq!(
        found[0].message,
        "Bridge 5:1-2 stood 1.0 m above the stream: built as a fill with 4 culvert pipes at scale 0.76"
    );
}

#[test]
fn a_crossing_without_a_pipe_is_told_once_with_what_is_in_the_way() {
    use naves_core::validate::{drop_piped, unlaid_violations};
    use naves_core::water::crossings::{CrossingKind, WaterCrossing};
    use naves_core::water::pipes::{Left, PipeRow, Unlaid};
    let left = |x: f64, kind: CrossingKind, why: Unlaid| Left {
        crossing: WaterCrossing {
            line: "5:1-2".to_string(),
            rail: x > 15.0,
            reach: "7#0".to_string(),
            at: (x, 20.0),
            along_m: x,
            angle_deg: 90.0,
            kind,
        },
        reach: "7#0".to_string(),
        why,
    };
    let all = [
        left(10.0, CrossingKind::Culvert, Unlaid::Room(0.44)),
        left(20.0, CrossingKind::Culvert, Unlaid::Buried),
        left(30.0, CrossingKind::Culvert, Unlaid::NoBed),
        // its water is told as closed
        left(40.0, CrossingKind::Bridge { added: false }, Unlaid::Buried),
    ];
    let found = unlaid_violations(&all, &[]);
    let of: Vec<((f64, f64), &str)> = found.iter().map(|v| (v.at, v.message.as_str())).collect();
    assert_eq!(
        of,
        [
            (
                (10.0, 20.0),
                "The road 5:1-2 closes 7#0: no pipe fits under it from bed to bed, 0.4 m of height are missing"
            ),
            (
                (20.0, 20.0),
                "The railway 5:1-2 closes 7#0: a pipe low enough to fit under it would end in the ground on its upper side"
            ),
            (
                (30.0, 20.0),
                "The railway 5:1-2 closes 7#0: the water has no bed there that a pipe could lie on"
            ),
        ]
    );
    assert!(found.iter().all(|v| v.rule == Rule::WaterCrossingClosed));
    // what was told when the roads were built is not told twice
    assert_eq!(unlaid_violations(&all, &found[..2]), found[2..]);

    // and what was told then is no longer so where pipes lead all the water through: not where an arm is left, nor at
    // another crossing of the same road
    let row = |served: &[&Left]| PipeRow {
        pipes: Vec::new(),
        taken: Vec::new(),
        serves: served.iter().map(|l| l.crossing.clone()).collect(),
    };
    let mut told = found.clone();
    drop_piped(&mut told, &[row(&[&all[0], &all[1]])], &all[1..2]);
    assert_eq!(told, found[1..]);
}

#[test]
fn a_row_of_pipes_under_two_bridges_counts_for_each_of_them() {
    use naves_core::culvert::{PIPE_PRESET, PlacedPipe};
    use naves_core::objects::{ObjectId, PlacedObject};
    use naves_core::water::crossings::{CrossingKind, WaterCrossing};
    use naves_core::water::pipes::PipeRow;
    let crossing = CulvertCrossing {
        kind: WaterKind::Stream,
        at: (10.0, 20.0),
        heading: (0.0, 1.0),
        ground: 100.0,
        height: 1.0,
        scale: 1.0,
        bottom: 100.0,
        count: 4,
    };
    let mut n = culvert_net(vec![crossing]);
    let mut second = n.bridge_fits[0].clone();
    second.stretches = vec!["6:1-2".to_string(), "6:2-3".to_string()];
    second.stretch = "6:1-2".to_string();
    n.bridge_fits.push(second);
    let pipe = |slot: u32| PlacedPipe {
        object: PlacedObject {
            id: Some(ObjectId {
                feature: "5:1-2".to_string(),
                preset: PIPE_PRESET.to_string(),
                slot,
            }),
            model: "pipe.p3d".to_string(),
            x: 10.0,
            y: 20.0,
            yaw: 0.0,
            scale: 0.5,
        },
        height: 100.0,
        pitch: 0.0,
        roll: 0.0,
    };
    let row = PipeRow {
        pipes: (0..3).map(pipe).collect(),
        taken: Vec::new(),
        serves: ["5:1-2", "6:1-2", "6:2-3"]
            .map(|line| WaterCrossing {
                line: line.to_string(),
                rail: false,
                reach: "7#0".to_string(),
                at: (10.0, 20.0),
                along_m: 10.0,
                angle_deg: 90.0,
                kind: CrossingKind::Bridge { added: false },
            })
            .into(),
    };
    let found = culvert_violations(&n, &[], &[row]);
    assert_eq!(found.len(), 2, "{found:?}");
    for told in &found {
        assert!(
            told.message
                .ends_with("built as a fill with 3 culvert pipes at scale 0.50"),
            "{}",
            told.message
        );
    }
}

#[test]
fn a_tunnel_levelled_into_a_crossing_is_no_underpass() {
    // a short tunnel under a low bridge is opened as an underpass first and then meets the bridge in a level crossing:
    // it is not below the bridge any more, so only the levelled crossing is reported
    let mut n = net(vec![road(0, PlacedKind::Piece, (10.0, 20.0))]);
    n.underpasses.push(Underpass {
        stretch: "7:3-4".to_string(),
        bridge: "5:1-2".to_string(),
        at: (10.0, 20.0),
    });
    n.levelled.push(Levelled {
        bridge: "5:1-2".to_string(),
        road: "7:3-4".to_string(),
        at: (10.0, 20.0),
        height_m: 0.2,
        line: None,
        pieces: Vec::new(),
    });
    let v = run(&n, &Profiles::default(), &conformed(), &[], &[], &[], &[]);
    assert!(only(Rule::TunnelMadeUnderpass, &v).is_empty(), "{v:?}");
    assert_eq!(only(Rule::BridgeLevelled, &v).len(), 1, "{v:?}");
}

#[test]
fn an_underpass_is_reported_where_it_crosses_under_its_bridge() {
    // the pieces of a short underpass carry the id of the stretches it continues, so the finding is placed by the
    // crossing of the two roads, not by a piece of the underpass' own stretch
    let mut n = net(vec![road(0, PlacedKind::Piece, (10.0, 20.0))]);
    n.underpasses.push(Underpass {
        stretch: "s".to_string(),
        bridge: "5:1-2".to_string(),
        at: (10.0, 20.0),
    });
    let v = run(&n, &Profiles::default(), &conformed(), &[], &[], &[], &[]);
    let found = only(Rule::TunnelMadeUnderpass, &v);
    assert_eq!(found.len(), 1, "{v:?}");
    assert!(
        found[0].message.contains("The tunnel s is") && found[0].message.contains("bridge 5:1-2"),
        "{}",
        found[0].message
    );
    assert_eq!(found[0].at, (10.0, 20.0));
    // a stretch with no piece of its own at all is still shown where it crosses under the bridge, not at the map's
    // first point
    let mut unplaced = net(vec![]);
    unplaced.underpasses.push(Underpass {
        stretch: "t".to_string(),
        bridge: "6:3-4".to_string(),
        at: (1234.5, 678.25),
    });
    let v = run(
        &unplaced,
        &Profiles::default(),
        &conformed(),
        &[],
        &[],
        &[],
        &[],
    );
    assert_eq!(only(Rule::TunnelMadeUnderpass, &v)[0].at, (1234.5, 678.25));
}

#[test]
fn a_rail_in_water_is_one_finding_for_each_run_and_a_dry_line_is_none() {
    let in_lake = water_test(&[lake()], &frame());
    // one line through the lake, one beside it, one that goes through, out and in again
    let through = [(250.0, 50.0), (250.0, 450.0)];
    let dry = [(20.0, 50.0), (20.0, 450.0)];
    let twice = [(200.0, 50.0), (200.0, 450.0), (300.0, 450.0), (300.0, 50.0)];
    let v = rail_in_water_violations(
        &[("20:1-2", &through), ("21:3-4", &dry), ("22:5-6", &twice)],
        &in_lake,
    );
    assert!(v.iter().all(|f| f.rule == Rule::RailInWater), "{v:?}");
    assert_eq!(only(Rule::RailInWater, &v).len(), 3, "{v:?}");
    // the finding is at the first sample in the water and names the stretch
    let first = &v[0];
    assert!((first.at.0 - 250.0).abs() < 1e-9);
    assert!(first.at.1 > 50.0 && first.at.1 < 250.0, "{:?}", first.at);
    assert!(first.message.contains("20:1-2"), "{}", first.message);
    assert_eq!(v.iter().filter(|f| f.message.contains("22:5-6")).count(), 2);
    assert!(v.iter().all(|f| !f.message.contains("21:3-4")));
    assert_eq!(Rule::RailInWater.id(), "rail_in_water");
    assert!(Rule::RailInWater.is_build_only());
    // a lake narrower than the step may slip between two samples: the step is the documented one
    assert!((RAIL_WATER_STEP_M - 5.0).abs() < 1e-12);
}

#[test]
fn a_rail_line_with_no_points_or_nothing_in_water_makes_no_finding() {
    let none = rail_in_water_violations(&[("a", &[]), ("b", &[(1.0, 1.0)])], &|_| false);
    assert_eq!(none.len(), 0);
    // a single point in water is a run of one
    let one = rail_in_water_violations(&[("b", &[(1.0, 1.0)])], &|_| true);
    assert_eq!(one.len(), 1);
}

#[test]
fn every_rail_rule_has_its_entry_in_the_manual() {
    let page = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../docs/manual/src/troubleshooting.md"),
    )
    .unwrap();
    let rail: Vec<Rule> = Rule::ALL
        .into_iter()
        .filter(|r| r.id().starts_with("rail_") || *r == Rule::RoadRailConflict)
        .collect();
    // the ten rules of the rail stage, the level crossing step, the plain switch, the lost point, the lost stretch, the
    // piece on a road and the water conflict
    assert_eq!(rail.len(), 16, "{rail:?}");
    for rule in rail {
        assert!(
            page.contains(&format!("**`{}` (warning)**", rule.id())),
            "{} has no entry in troubleshooting.md",
            rule.id()
        );
        assert!(rule.is_build_only(), "{}", rule.id());
    }
}

#[test]
fn a_line_that_is_not_finite_or_enormous_is_looked_at_a_bounded_number_of_times() {
    let count = std::cell::Cell::new(0_u32);
    let wet = |_: (f64, f64)| {
        count.set(count.get() + 1);
        false
    };
    let huge = [(0.0, 0.0), (1e15, 0.0)];
    let inf = [(0.0, 0.0), (f64::INFINITY, 0.0)];
    let nan = [(0.0, 0.0), (f64::NAN, 1.0)];
    let found = rail_in_water_violations(&[("h", &huge), ("i", &inf), ("n", &nan)], &wet);
    assert_eq!(found.len(), 0);
    assert!(count.get() < 30_000, "{} looks", count.get());
}

#[test]
fn a_family_is_a_rail_by_its_line_kind() {
    for family in Family::ALL.into_iter().chain(Family::RAILS) {
        assert_eq!(
            family.is_rail(),
            family.line_kind() == naves_core::catalog::LineKind::Rail,
            "{family:?}"
        );
    }
    assert!(Family::RailSmall.is_rail() && !Family::Asf3.is_rail());
}

// ---- the tree checks ----

mod trees {
    use naves_core::climate::Climate;
    use naves_core::heightmap::Heightmap;
    use naves_core::objects::PlacedObject;
    use naves_core::project::Scale;
    use naves_core::surround::{ExclusionMask, KeepKind, KeptShape, Outline, Surroundings};
    use naves_core::validate::{Rule, VegetationChecks, Violation, check_vegetation};
    use naves_core::vegetation::VegetationReport;
    use naves_core::vegetation::bands::{Band, TreeLineProfile, Wander, default_bands};
    use naves_core::vegetation::tags::{Kind, Leaf, Stand, TreeTags};
    use std::collections::BTreeMap;

    fn tree(x: f64, y: f64) -> PlacedObject {
        PlacedObject {
            id: None,
            model: "dz\\plants\\tree\\t_piceaabies_2f.p3d".to_string(),
            x,
            y,
            yaw: 0.0,
            scale: 1.0,
        }
    }

    fn square(kind: KeepKind, at: (f64, f64), half: f64) -> KeptShape {
        KeptShape {
            kind,
            outline: Outline::Ring {
                outer: vec![
                    (at.0 - half, at.1 - half),
                    (at.0 + half, at.1 - half),
                    (at.0 + half, at.1 + half),
                    (at.0 - half, at.1 + half),
                ],
                holes: Vec::new(),
            },
            trees_m: 3.0,
            bushes_m: 1.0,
            way: None,
            crown_air_m: None,
        }
    }

    fn strip(kind: KeepKind, y: f64) -> KeptShape {
        KeptShape {
            kind,
            outline: Outline::Strip {
                line: vec![(0.0, y), (400.0, y)],
                half_m: 3.5,
            },
            trees_m: 3.0,
            bushes_m: 1.0,
            way: None,
            crown_air_m: None,
        }
    }

    fn mask(shapes: Vec<KeptShape>) -> ExclusionMask {
        let s = Surroundings {
            lines: Vec::new(),
            kept: shapes,
        };
        ExclusionMask::new(&s, 500.0)
    }

    fn hm(height: f32) -> Heightmap {
        Heightmap {
            size: 64,
            cell_m: 500.0 / 64.0,
            h: vec![height; 64 * 64],
        }
    }

    fn scale() -> Scale {
        Scale {
            horizontal: 1.0,
            height: 1.0,
        }
    }

    const BUSH: &str = "dz\\plants\\bush\\b_corylus.p3d";
    const PINE: &str = "dz\\plants\\tree\\t_pinussylvestris_1s.p3d";
    const BIG_PINE: &str = "dz\\plants\\tree\\t_pinussylvestris_3f.p3d";

    fn tags() -> BTreeMap<String, TreeTags> {
        let tag = |kind| TreeTags {
            species: "x".to_string(),
            leaf: Leaf::Broadleaved,
            kind,
            size: 1,
            stand: Stand::Forest,
            climate: Vec::new(),
            variant: None,
            hedge: false,
            fruit: false,
            riparian: false,
            belt: false,
        };
        BTreeMap::from([
            (
                "dz\\plants\\tree\\t_piceaabies_2f.p3d".to_string(),
                tag(Kind::Tree),
            ),
            (BUSH.to_string(), tag(Kind::Bush)),
            (
                PINE.to_string(),
                TreeTags {
                    species: "pinussylvestris".to_string(),
                    ..tag(Kind::Tree)
                },
            ),
            (
                BIG_PINE.to_string(),
                TreeTags {
                    species: "pinussylvestris".to_string(),
                    size: 3,
                    ..tag(Kind::Tree)
                },
            ),
        ])
    }

    /// `check_vegetation` on a ground of `height` metres with the alpine tree line.
    fn check(
        trees: &[PlacedObject],
        mask: &ExclusionMask,
        bands: &[Band],
        height: f32,
        report: &VegetationReport,
    ) -> Vec<Violation> {
        let (hm, scale, tags) = (hm(height), scale(), tags());
        let ground = VegetationChecks {
            bands,
            hm: &hm,
            scale: &scale,
            wander: Wander {
                seed: 0,
                southern: false,
                profile: TreeLineProfile::Alpine,
            },
            tags: &tags,
        };
        check_vegetation(trees, mask, &ground, report)
    }

    fn bush(x: f64, y: f64) -> PlacedObject {
        PlacedObject {
            model: BUSH.to_string(),
            ..tree(x, y)
        }
    }

    fn run(
        trees: &[PlacedObject],
        shapes: Vec<KeptShape>,
        bands: &[Band],
        height: f32,
        report: &VegetationReport,
    ) -> Vec<Rule> {
        check(trees, &mask(shapes), bands, height, report)
            .iter()
            .map(|v| v.rule)
            .collect()
    }

    fn bands() -> Vec<Band> {
        default_bands(Climate::Temperate)
    }

    #[test]
    fn a_tree_on_a_road_or_path_is_reported() {
        let r = VegetationReport::default();
        for kind in [KeepKind::Road, KeepKind::Path] {
            let found = run(
                &[tree(100.0, 100.5)],
                vec![strip(kind, 100.0)],
                &bands(),
                100.0,
                &r,
            );
            assert_eq!(found, vec![Rule::TreeOnRoad], "{kind:?}");
        }
    }

    #[test]
    fn a_tree_in_water_is_reported() {
        let r = VegetationReport::default();
        let found = run(
            &[tree(50.0, 50.0)],
            vec![square(KeepKind::WaterBank, (50.0, 50.0), 20.0)],
            &bands(),
            100.0,
            &r,
        );
        assert_eq!(found, vec![Rule::TreeInWater]);
    }

    #[test]
    fn a_tree_on_a_rail_bed_is_reported() {
        let r = VegetationReport::default();
        let found = run(
            &[tree(100.0, 101.0)],
            vec![strip(KeepKind::RailBed, 100.0)],
            &bands(),
            100.0,
            &r,
        );
        assert_eq!(found, vec![Rule::TreeOnRail]);
    }

    #[test]
    fn a_tree_in_a_building_lot_deck_or_placed_model_is_reported() {
        let r = VegetationReport::default();
        for kind in [
            KeepKind::Building,
            KeepKind::Lot,
            KeepKind::Deck,
            KeepKind::PlacedModel,
        ] {
            let found = run(
                &[tree(50.0, 50.0)],
                vec![square(kind, (50.0, 50.0), 10.0)],
                &bands(),
                100.0,
                &r,
            );
            assert_eq!(found, vec![Rule::TreeInBuilding], "{kind:?}");
        }
    }

    #[test]
    fn a_tree_above_the_tree_line_is_reported() {
        let r = VegetationReport::default();
        let found = run(&[tree(10.0, 10.0)], Vec::new(), &bands(), 2500.0, &r);
        assert_eq!(found, vec![Rule::TreeAboveTreeLine]);
    }

    #[test]
    fn tree_above_tree_line_uses_the_effective_height() {
        let r = VegetationReport::default();
        // 2040 m real is in the dwarf-pine belt, but within its lowest 100 m, where single trees stand
        let found = run(&[tree(10.0, 10.0)], Vec::new(), &bands(), 2040.0, &r);
        assert_eq!(found, Vec::<Rule>::new());
        // 2160 m is above the belt's Kampfzone whatever the noise (60 m) says
        let found = run(&[tree(10.0, 10.0)], Vec::new(), &bands(), 2160.0, &r);
        assert_eq!(found, vec![Rule::TreeAboveTreeLine]);
        // a band without trees never has a Kampfzone of its own
        let bushes_only = vec![Band {
            below_m: 3000.0,
            broadleaved: 0.0,
            density: 1.0,
            trees: Vec::new(),
            bushes: vec![("picea".to_string(), 1.0)],
        }];
        let found = run(&[tree(10.0, 10.0)], Vec::new(), &bushes_only, 100.0, &r);
        assert_eq!(found, vec![Rule::TreeAboveTreeLine]);
        // the message says which height counted
        let found = check(&[tree(10.0, 10.0)], &mask(Vec::new()), &bands(), 2500.0, &r);
        assert!(
            found[0].message.contains("effective"),
            "{}",
            found[0].message
        );
    }

    fn of_fill(fill: &str, at: (f64, f64)) -> PlacedObject {
        PlacedObject {
            id: Some(naves_core::objects::ObjectId {
                feature: format!("{fill}:1:2"),
                preset: "veg".to_string(),
                slot: 0,
            }),
            ..tree(at.0, at.1)
        }
    }

    #[test]
    fn a_tree_of_the_dwarf_pine_fill_is_fine_in_the_belt_and_nowhere_else_above_the_line() {
        let r = VegetationReport::default();
        // 2200 m is the middle of the belt (2000 to 2300 m), whatever the noise says
        let pine = PlacedObject {
            model: PINE.to_string(),
            ..of_fill("dwarf_pine", (10.0, 10.0))
        };
        assert_eq!(
            run(
                std::slice::from_ref(&pine),
                Vec::new(),
                &bands(),
                2200.0,
                &r
            ),
            Vec::<Rule>::new()
        );
        // a tree of the forest at the same height is a finding
        let forest = of_fill("forest", (10.0, 10.0));
        assert_eq!(
            run(&[forest], Vec::new(), &bands(), 2200.0, &r),
            vec![Rule::TreeAboveTreeLine]
        );
        // and the pine is a finding above the belt
        assert_eq!(
            run(&[pine], Vec::new(), &bands(), 2500.0, &r),
            vec![Rule::TreeAboveTreeLine]
        );
    }

    #[test]
    fn tree_above_tree_line_accepts_only_belt_plants() {
        let r = VegetationReport::default();
        // 2200 m: the middle of the belt. A spruce of the dwarf-pine fill is no dwarf pine
        let spruce = of_fill("dwarf_pine", (10.0, 10.0));
        assert_eq!(
            run(&[spruce], Vec::new(), &bands(), 2200.0, &r),
            vec![Rule::TreeAboveTreeLine]
        );
        // the small pine and the bushes of the belt are fine
        let pine = PlacedObject {
            model: PINE.to_string(),
            ..of_fill("dwarf_pine/thicket", (10.0, 10.0))
        };
        let bush = PlacedObject {
            model: BUSH.to_string(),
            ..of_fill("dwarf_pine", (20.0, 10.0))
        };
        assert_eq!(
            run(&[pine, bush], Vec::new(), &bands(), 2200.0, &r),
            Vec::<Rule>::new()
        );
    }

    #[test]
    fn a_small_pine_of_belt_scrub_is_fine_in_the_belt_only() {
        let r = VegetationReport::default();
        let pine = |fill: &str| PlacedObject {
            model: PINE.to_string(),
            ..of_fill(fill, (10.0, 10.0))
        };
        for fill in ["scrub", "corridor_scrub"] {
            assert_eq!(
                run(&[pine(fill)], Vec::new(), &bands(), 2200.0, &r),
                Vec::<Rule>::new(),
                "{fill}"
            );
            // above the belt the pine is a finding
            assert_eq!(
                run(&[pine(fill)], Vec::new(), &bands(), 2500.0, &r),
                vec![Rule::TreeAboveTreeLine],
                "{fill}"
            );
        }
        // another tree of scrub in the belt is still a finding
        assert_eq!(
            run(
                &[of_fill("scrub", (10.0, 10.0))],
                Vec::new(),
                &bands(),
                2200.0,
                &r
            ),
            vec![Rule::TreeAboveTreeLine]
        );
    }

    #[test]
    fn only_a_small_scots_pine_is_a_belt_plant() {
        let r = VegetationReport::default();
        // 2200 m is the middle of the belt: a Scots pine of size 3 is a forest tree, whichever fill it belongs to
        for fill in ["dwarf_pine", "scrub", "single_tree"] {
            let big = PlacedObject {
                model: BIG_PINE.to_string(),
                ..of_fill(fill, (10.0, 10.0))
            };
            let found = run(&[big], Vec::new(), &bands(), 2200.0, &r);
            assert_eq!(found, vec![Rule::TreeAboveTreeLine], "{fill}");
        }
    }

    #[test]
    fn a_bush_above_the_tree_line_is_no_finding() {
        let r = VegetationReport::default();
        let found = run(&[bush(10.0, 10.0)], Vec::new(), &bands(), 2500.0, &r);
        assert_eq!(found, Vec::<Rule>::new());
    }

    #[test]
    fn a_tree_in_a_band_with_bushes_only_is_reported() {
        let r = VegetationReport::default();
        let bushes_only = vec![Band {
            below_m: 3000.0,
            broadleaved: 0.0,
            density: 1.0,
            trees: Vec::new(),
            bushes: vec![("betula".to_string(), 1.0)],
        }];
        let found = run(&[tree(10.0, 10.0)], Vec::new(), &bushes_only, 2500.0, &r);
        assert_eq!(found, vec![Rule::TreeAboveTreeLine]);
    }

    #[test]
    fn a_tree_in_a_piste_or_aeroway_is_reported_and_the_tree_line_still_runs() {
        let r = VegetationReport::default();
        for kind in [KeepKind::Piste, KeepKind::Aeroway] {
            let found = run(
                &[tree(50.0, 50.0)],
                vec![square(kind, (50.0, 50.0), 20.0)],
                &bands(),
                2500.0,
                &r,
            );
            assert_eq!(found, vec![Rule::TreeInBuilding, Rule::TreeAboveTreeLine]);
        }
        // under a power line, where only the tree line can speak
        let found = run(
            &[tree(100.0, 100.5)],
            vec![strip(KeepKind::PowerLine, 100.0)],
            &bands(),
            2500.0,
            &r,
        );
        assert_eq!(found, vec![Rule::TreeAboveTreeLine]);
    }

    #[test]
    fn dropped_followers_are_one_finding_with_the_worst_site() {
        let r = VegetationReport {
            followers_dropped: 3,
            followers_dropped_site: Some((12.0, 34.0)),
            ..VegetationReport::default()
        };
        let found = check(&[], &mask(Vec::new()), &bands(), 100.0, &r);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].rule, Rule::VegetationFollowersDropped);
        assert_eq!(found[0].at, (12.0, 34.0));
        assert!(
            found[0].message.starts_with("3 hedges"),
            "{}",
            found[0].message
        );
    }

    #[test]
    fn a_clean_build_has_no_tree_findings() {
        let r = VegetationReport::default();
        let trees = [tree(100.0, 120.0), tree(300.0, 300.0), tree(60.0, 400.0)];
        let shapes = vec![
            strip(KeepKind::Road, 100.0),
            square(KeepKind::Building, (300.0, 100.0), 10.0),
            square(KeepKind::WaterBank, (400.0, 400.0), 20.0),
        ];
        let found: Vec<Rule> = run(&trees, shapes, &bands(), 100.0, &r);
        assert_eq!(found, Vec::<Rule>::new());
    }

    #[test]
    fn the_rules_are_build_only_with_their_ids() {
        for (rule, id) in [
            (Rule::TreeOnRoad, "tree_on_road"),
            (Rule::TreeInWater, "tree_in_water"),
            (Rule::TreeOnRail, "tree_on_rail"),
            (Rule::TreeInBuilding, "tree_in_building"),
            (Rule::TreeAboveTreeLine, "tree_above_tree_line"),
            (
                Rule::VegetationFollowersDropped,
                "vegetation_followers_dropped",
            ),
        ] {
            assert_eq!(rule.id(), id);
            assert!(rule.is_build_only());
            assert!(Rule::ALL.contains(&rule));
        }
    }
}
