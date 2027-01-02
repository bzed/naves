// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the build says of its buildings (design 6.10): each finding of `naves_core::buildings::findings`, with a case
//! that gives it and one just beside the limit that does not, the one finding of a building of several parts, and the
//! order the findings come in.
//!
//! The plan, what stands and the terrain are made here by hand, so that a finding can be asked for exactly: the whole
//! stage has its tests in `buildings_stage.rs` and in the build's own `naves-export/tests/buildings.rs`.

use std::collections::BTreeMap;

use naves_core::buildings::network::RoadChanges;
use naves_core::buildings::{
    BuildingId, BuildingPlan, BuildingsBuilt, Category, DropReason, EarthReport, Fault,
    FindingsInput, GroundFault, PlacedBuilding, Role, Site, StepTimes, UserSite, UserSites,
    findings,
};
use naves_core::flat::{Point, Rect};
use naves_core::heightmap::Heightmap;
use naves_core::surround::{KeepKind, KeptShape, Outline, Surroundings};
use naves_core::validate::{Rule, Violation};

#[path = "common/buildings.rs"]
mod buildings;

use buildings::{kept, site, terrain};

const SIDE_M: f32 = 256.0;
const CELL_M: f32 = 4.0;
const EAST: Point = (1.0, 0.0);
const HOUSE: &[(&str, &str)] = &[("building", "yes")];
const CHURCH: &[(&str, &str)] = &[("building", "church"), ("name", "St. Peter")];

fn flat(height: f64) -> Heightmap {
    terrain(SIDE_M, CELL_M, |_, _| height)
}

/// The plan with nothing chosen: `roles` and `categories` are per site, `dropped` is what became of the rest.
fn plan_of(
    sites: &[Site],
    roles: Vec<Role>,
    categories: Vec<Option<Category>>,
    dropped: Vec<(BuildingId, DropReason)>,
) -> BuildingPlan<'static> {
    BuildingPlan {
        chosen: vec![None; sites.len()],
        groups: Vec::new(),
        changes: RoadChanges::default(),
        dropped,
        roles,
        categories,
        suits: Vec::new(),
        feet: vec![None; sites.len()],
        side_len_m: BTreeMap::new(),
        raised: 0,
        reserve: Vec::new(),
        streets: Vec::new(),
        varied: 0,
    }
}

/// A building that stands: a house of 10 m by 6 m around `at`, with a door on its south side.
fn placed_there(id: BuildingId, at: Point, model: &str, by_user: bool) -> PlacedBuilding {
    let (a, b) = (10.0, 6.0);
    let (x, y) = at;
    let outline = vec![
        (x - a, y - b),
        (x + a, y - b),
        (x + a, y + b),
        (x - a, y + b),
    ];
    let front = Rect {
        centre: (x, y - b - 1.0),
        along: EAST,
        half: (a, 1.0),
    };
    PlacedBuilding {
        id,
        slot: 0,
        model: model.to_string(),
        at,
        yaw: 0.0,
        zero_m: 100.0,
        moved_m: 0.0,
        gap_m: 0.0,
        step_m: 0.0,
        by_user,
        outline,
        fronts: vec![front],
        height_m: 6.0,
    }
}

/// What stands, as the findings read it: the terrain handed in is the one the buildings shaped.
fn built_of(
    buildings: Vec<PlacedBuilding>,
    dropped: Vec<(BuildingId, DropReason)>,
) -> BuildingsBuilt {
    BuildingsBuilt {
        buildings,
        heightmap: flat(100.0),
        dropped,
        earth: EarthReport::default(),
        saved: 0,
        took_s: StepTimes::default(),
    }
}

/// The findings of a plan, what stands and the terrain, with an empty map as built and no user edit.
fn told(plan: &BuildingPlan<'_>, sites: &[Site], built: &BuildingsBuilt) -> Vec<Violation> {
    told_in(plan, sites, built, &Beside::default())
}

/// What the findings read beside the plan and what stands: the faults, the map as built, the models the user placed, how
/// far the ground under each building was moved and what the user decided. The empty case is `Default`.
#[derive(Default)]
struct Beside {
    faults: Vec<(BuildingId, Fault)>,
    around: Surroundings,
    placed: Surroundings,
    pads: BTreeMap<BuildingId, f64>,
    user: UserSites,
}

/// The findings, with everything they read given.
fn told_in(
    plan: &BuildingPlan<'_>,
    sites: &[Site],
    built: &BuildingsBuilt,
    beside: &Beside,
) -> Vec<Violation> {
    findings(&FindingsInput {
        plan,
        sites,
        built,
        faults: &beside.faults,
        around: &beside.around,
        placed: &beside.placed,
        pads: &beside.pads,
        user: &beside.user,
        map_m: f64::from(SIDE_M),
    })
}

/// The findings of `rule`.
fn of_rule(found: &[Violation], rule: Rule) -> Vec<&Violation> {
    found.iter().filter(|v| v.rule == rule).collect()
}

// --- landmark_dropped

#[test]
fn a_landmark_without_room_is_told_with_its_name() {
    let sites = vec![site(7, (100.0, 100.0), 10.0, 8.0, CHURCH)];
    let plan = plan_of(
        &sites,
        vec![Role::Landmark],
        vec![Some(Category::Church)],
        vec![(BuildingId::Way(7), DropReason::NoRoom)],
    );
    let found = told(&plan, &sites, &built_of(Vec::new(), plan.dropped.clone()));
    let told_of_it = of_rule(&found, Rule::LandmarkDropped);
    assert_eq!(told_of_it.len(), 1, "{found:?}");
    let message = &told_of_it[0].message;
    assert!(message.contains("St. Peter"), "{message}");
    assert!(message.contains("way/7"), "{message}");
    assert!(message.contains("a church"), "{message}");
    assert!(message.contains("no room"), "{message}");
}

#[test]
fn a_landmark_dropped_for_another_reason_is_no_finding() {
    let sites = vec![site(7, (100.0, 100.0), 10.0, 8.0, CHURCH)];
    for reason in [DropReason::Density, DropReason::UserDeleted] {
        let plan = plan_of(
            &sites,
            vec![Role::Landmark],
            vec![Some(Category::Church)],
            vec![(BuildingId::Way(7), reason)],
        );
        let found = told(&plan, &sites, &built_of(Vec::new(), plan.dropped.clone()));
        assert!(
            of_rule(&found, Rule::LandmarkDropped).is_empty(),
            "{reason:?}: {found:?}"
        );
    }
}

#[test]
fn a_building_that_is_no_landmark_is_dropped_in_silence() {
    let sites = vec![site(7, (100.0, 100.0), 10.0, 8.0, HOUSE)];
    let plan = plan_of(
        &sites,
        vec![Role::Main],
        vec![Some(Category::House)],
        vec![(BuildingId::Way(7), DropReason::NoRoom)],
    );
    let found = told(&plan, &sites, &built_of(Vec::new(), plan.dropped.clone()));
    assert!(
        of_rule(&found, Rule::LandmarkDropped).is_empty(),
        "{found:?}"
    );
}

// --- building_no_free_entrance

#[test]
fn a_house_with_no_free_door_is_told() {
    let building = placed_there(BuildingId::Way(7), (100.0, 100.0), "house.p3d", false);
    let front = building.fronts[0];
    // water over the whole ground in front of the door
    let mut around = Surroundings::default();
    around.kept.push(kept(
        KeepKind::WaterBank,
        Outline::Ring {
            outer: front.corners().to_vec(),
            holes: Vec::new(),
        },
    ));
    let sites = vec![site(7, (100.0, 100.0), 10.0, 6.0, HOUSE)];
    let plan = plan_of(
        &sites,
        vec![Role::Main],
        vec![Some(Category::House)],
        vec![],
    );
    let built = built_of(vec![building], Vec::new());
    let found = told_in(
        &plan,
        &sites,
        &built,
        &Beside {
            around,
            ..Beside::default()
        },
    );
    let told_of_it = of_rule(&found, Rule::BuildingNoFreeEntrance);
    assert_eq!(told_of_it.len(), 1, "{found:?}");
    assert!(told_of_it[0].message.contains("way/7"));
    assert!(told_of_it[0].message.contains("house.p3d"));
}

#[test]
fn a_door_on_a_street_is_free() {
    let building = placed_there(BuildingId::Way(7), (100.0, 100.0), "house.p3d", false);
    let front = building.fronts[0];
    let mut around = Surroundings::default();
    // the street the house stands along is no obstacle: houses stand along roads on purpose
    around.kept.push(kept(
        KeepKind::Road,
        Outline::Strip {
            line: front.corners()[0..2].to_vec(),
            half_m: 3.5,
        },
    ));
    let sites = vec![site(7, (100.0, 100.0), 10.0, 6.0, HOUSE)];
    let plan = plan_of(
        &sites,
        vec![Role::Main],
        vec![Some(Category::House)],
        vec![],
    );
    let built = built_of(vec![building], Vec::new());
    let found = told_in(
        &plan,
        &sites,
        &built,
        &Beside {
            around,
            ..Beside::default()
        },
    );
    assert!(
        of_rule(&found, Rule::BuildingNoFreeEntrance).is_empty(),
        "{found:?}"
    );
}

#[test]
fn a_door_on_a_road_piece_is_free() {
    let building = placed_there(BuildingId::Way(7), (100.0, 100.0), "house.p3d", false);
    let front = building.fronts[0];
    // the build keeps the outline of every solid object it places this way, the pieces of a road among them: a door
    // that a piece of road stands in front of is free, as the road is
    let mut around = Surroundings::default();
    around.kept.push(kept(
        KeepKind::PlacedModel,
        Outline::Ring {
            outer: front.corners().to_vec(),
            holes: Vec::new(),
        },
    ));
    let sites = vec![site(7, (100.0, 100.0), 10.0, 6.0, HOUSE)];
    let plan = plan_of(
        &sites,
        vec![Role::Main],
        vec![Some(Category::House)],
        vec![],
    );
    let built = built_of(vec![building], Vec::new());
    let found = told_in(
        &plan,
        &sites,
        &built,
        &Beside {
            around,
            ..Beside::default()
        },
    );
    assert!(
        of_rule(&found, Rule::BuildingNoFreeEntrance).is_empty(),
        "{found:?}"
    );
}

#[test]
fn a_model_the_user_placed_before_the_only_door_is_told() {
    let building = placed_there(BuildingId::Way(7), (100.0, 100.0), "house.p3d", false);
    let front = building.fronts[0];
    // a model the user put over the ground in front of the door: that one is in the way
    let mut placed = Surroundings::default();
    placed.kept.push(kept(
        KeepKind::PlacedModel,
        Outline::Ring {
            outer: front.corners().to_vec(),
            holes: Vec::new(),
        },
    ));
    let sites = vec![site(7, (100.0, 100.0), 10.0, 6.0, HOUSE)];
    let plan = plan_of(
        &sites,
        vec![Role::Main],
        vec![Some(Category::House)],
        vec![],
    );
    let built = built_of(vec![building], Vec::new());
    let found = told_in(
        &plan,
        &sites,
        &built,
        &Beside {
            placed,
            ..Beside::default()
        },
    );
    let told_of_it = of_rule(&found, Rule::BuildingNoFreeEntrance);
    assert_eq!(told_of_it.len(), 1, "{found:?}");
    let message = &told_of_it[0].message;
    assert!(message.contains("way/7"), "{message}");
    assert!(message.contains("a model the user placed"), "{message}");
}

#[test]
fn a_building_the_user_put_is_no_obstacle_to_its_own_door() {
    let building = placed_there(BuildingId::Way(7), (100.0, 100.0), "house.p3d", true);
    // the user's own building comes back among the outlines of the user's models: it is that building, not something in
    // front of its doors
    let mut placed = Surroundings::default();
    placed.kept.push(kept(
        KeepKind::PlacedModel,
        Outline::Ring {
            outer: building.outline.clone(),
            holes: Vec::new(),
        },
    ));
    let sites = vec![site(7, (100.0, 100.0), 10.0, 6.0, HOUSE)];
    let plan = plan_of(
        &sites,
        vec![Role::Main],
        vec![Some(Category::House)],
        vec![],
    );
    let built = built_of(vec![building], Vec::new());
    let found = told_in(
        &plan,
        &sites,
        &built,
        &Beside {
            placed,
            ..Beside::default()
        },
    );
    assert!(
        of_rule(&found, Rule::BuildingNoFreeEntrance).is_empty(),
        "{found:?}"
    );
}

/// A ring of `outer` with a hole at `hole`, keeping water.
fn water_with_a_hole(outer: Rect, hole: Rect) -> KeptShape {
    kept(
        KeepKind::WaterBank,
        Outline::Ring {
            outer: outer.corners().to_vec(),
            holes: vec![hole.corners().to_vec()],
        },
    )
}

/// A building whose only door is on a lake: the water is `around`.
fn a_house_at_a_lake(around: Surroundings) -> Vec<Violation> {
    let building = placed_there(BuildingId::Way(7), (100.0, 100.0), "house.p3d", false);
    let sites = vec![site(7, (100.0, 100.0), 10.0, 6.0, HOUSE)];
    let plan = plan_of(
        &sites,
        vec![Role::Main],
        vec![Some(Category::House)],
        vec![],
    );
    let built = built_of(vec![building], Vec::new());
    told_in(
        &plan,
        &sites,
        &built,
        &Beside {
            around,
            ..Beside::default()
        },
    )
}

#[test]
fn a_house_on_an_island_has_a_free_door() {
    // the island the house stands on is a hole of the lake: the ground in front of the door is on the island
    let mut around = Surroundings::default();
    around.kept.push(water_with_a_hole(
        Rect {
            centre: (110.0, 110.0),
            along: EAST,
            half: (60.0, 60.0),
        },
        Rect {
            centre: (100.0, 100.0),
            along: EAST,
            half: (15.0, 15.0),
        },
    ));
    let found = a_house_at_a_lake(around);
    assert!(
        of_rule(&found, Rule::BuildingNoFreeEntrance).is_empty(),
        "{found:?}"
    );
}

#[test]
fn a_door_that_crosses_the_edge_of_an_island_is_not_free() {
    // the middle of the ground in front of the door is on the island, and half of it is in the lake
    let mut around = Surroundings::default();
    around.kept.push(water_with_a_hole(
        Rect {
            centre: (110.0, 110.0),
            along: EAST,
            half: (60.0, 60.0),
        },
        Rect {
            centre: (100.0, 95.0),
            along: EAST,
            half: (5.0, 3.0),
        },
    ));
    let found = a_house_at_a_lake(around);
    assert_eq!(
        of_rule(&found, Rule::BuildingNoFreeEntrance).len(),
        1,
        "{found:?}"
    );
}

#[test]
fn a_door_in_front_of_another_house_is_not_free() {
    let first = placed_there(BuildingId::Way(7), (100.0, 100.0), "house.p3d", false);
    let front = first.fronts[0];
    // a second house over the ground in front of the first one's door
    let mut second = placed_there(
        BuildingId::Way(8),
        (front.centre.0, front.centre.1 - 6.0),
        "house.p3d",
        false,
    );
    second.fronts.clear();
    let sites = vec![
        site(7, (100.0, 100.0), 10.0, 6.0, HOUSE),
        site(8, (100.0, 88.0), 10.0, 6.0, HOUSE),
    ];
    let plan = plan_of(
        &sites,
        vec![Role::Main, Role::Main],
        vec![Some(Category::House), Some(Category::House)],
        vec![],
    );
    let built = built_of(vec![first, second], Vec::new());
    let found = told(&plan, &sites, &built);
    let told_of_it = of_rule(&found, Rule::BuildingNoFreeEntrance);
    assert_eq!(told_of_it.len(), 1, "{found:?}");
    let message = &told_of_it[0].message;
    assert!(message.contains("way/7"), "{message}");
    // what stands in front of the door is named
    assert!(message.contains("the building way/8"), "{message}");
}

#[test]
fn a_door_off_the_map_is_not_free() {
    // the door is 1 m in front of a wall at the very edge of the map
    let building = placed_there(BuildingId::Way(7), (5.0, 6.0), "house.p3d", false);
    let sites = vec![site(7, (5.0, 6.0), 10.0, 6.0, HOUSE)];
    let plan = plan_of(
        &sites,
        vec![Role::Main],
        vec![Some(Category::House)],
        vec![],
    );
    let built = built_of(vec![building], Vec::new());
    let found = told(&plan, &sites, &built);
    assert_eq!(
        of_rule(&found, Rule::BuildingNoFreeEntrance).len(),
        1,
        "{found:?}"
    );
}

#[test]
fn a_part_of_a_palace_is_a_wall_for_the_doors_of_the_others() {
    // the first part's only door looks at the second part's wall
    let first = placed_there(BuildingId::Way(7), (100.0, 100.0), "palace_a.p3d", false);
    let mut second = placed_there(BuildingId::Way(7), (100.0, 87.0), "palace_b.p3d", false);
    second.slot = 1;
    second.fronts.clear();
    let sites = vec![site(7, (110.0, 100.0), 30.0, 6.0, HOUSE)];
    let plan = plan_of(
        &sites,
        vec![Role::Main],
        vec![Some(Category::Palace)],
        vec![],
    );
    let built = built_of(vec![first, second], Vec::new());
    let found = told(&plan, &sites, &built);
    let told_of_it = of_rule(&found, Rule::BuildingNoFreeEntrance);
    assert_eq!(told_of_it.len(), 1, "{found:?}");
    let message = &told_of_it[0].message;
    assert!(message.contains("another part of it"), "{message}");
}

#[test]
fn a_part_of_a_palace_is_no_wall_for_its_own_doors() {
    // the door of the second part looks at its own wall, which is no obstacle to it
    let first = placed_there(BuildingId::Way(7), (100.0, 100.0), "palace_a.p3d", false);
    let mut second = placed_there(BuildingId::Way(7), (100.0, 87.0), "palace_b.p3d", false);
    second.slot = 1;
    let mut both = vec![first, second];
    both[1].fronts = vec![Rect {
        centre: (100.0, 87.0 - 6.0 - 1.0),
        along: EAST,
        half: (10.0, 1.0),
    }];
    both[0].fronts.clear();
    let sites = vec![site(7, (110.0, 100.0), 30.0, 6.0, HOUSE)];
    let plan = plan_of(
        &sites,
        vec![Role::Main],
        vec![Some(Category::Palace)],
        vec![],
    );
    let built = built_of(both, Vec::new());
    let found = told(&plan, &sites, &built);
    assert!(
        of_rule(&found, Rule::BuildingNoFreeEntrance).is_empty(),
        "{found:?}"
    );
}

#[test]
fn a_palace_is_one_building_of_two_findings() {
    // two parts of one building, each with its door on water: one finding, not two
    let first = placed_there(BuildingId::Way(7), (100.0, 100.0), "palace_a.p3d", false);
    let mut second = placed_there(BuildingId::Way(7), (120.0, 100.0), "palace_b.p3d", false);
    second.slot = 1;
    let fronts = [first.fronts[0], second.fronts[0]];
    let mut around = Surroundings::default();
    for front in fronts {
        around.kept.push(kept(
            KeepKind::WaterBank,
            Outline::Ring {
                outer: front.corners().to_vec(),
                holes: Vec::new(),
            },
        ));
    }
    let sites = vec![site(7, (110.0, 100.0), 30.0, 6.0, HOUSE)];
    let plan = plan_of(
        &sites,
        vec![Role::Main],
        vec![Some(Category::Palace)],
        vec![],
    );
    let built = built_of(vec![first, second], Vec::new());
    let found = told_in(
        &plan,
        &sites,
        &built,
        &Beside {
            around,
            ..Beside::default()
        },
    );
    assert_eq!(
        of_rule(&found, Rule::BuildingNoFreeEntrance).len(),
        1,
        "{found:?}"
    );
}

// --- building_pad_at_limit

/// A building that stands and how far the ground under it was moved: its OpenStreetMap number, the metres, its role
/// and whether the user put it.
type Pad = (i64, f64, Role, bool);

/// The findings of a row of buildings that stand, each with the ground under it moved as its [`Pad`] says. They stand
/// 20 m apart, so that none is in the way of another.
#[expect(
    clippy::cast_precision_loss,
    reason = "the numbers of the buildings of these tests are small"
)]
fn pad_findings(pads: &[Pad]) -> Vec<Violation> {
    let at = |i: usize| (20.0 + 20.0 * i as f64, 100.0);
    let sites: Vec<Site> = pads
        .iter()
        .enumerate()
        .map(|(i, &(n, _, _, _))| site(n, at(i), 10.0, 6.0, HOUSE))
        .collect();
    let plan = plan_of(
        &sites,
        pads.iter().map(|&(_, _, role, _)| role).collect(),
        vec![Some(Category::House); pads.len()],
        vec![],
    );
    let built = built_of(
        pads.iter()
            .enumerate()
            .map(|(i, &(n, _, _, by_user))| {
                placed_there(BuildingId::Way(n), at(i), "house.p3d", by_user)
            })
            .collect(),
        Vec::new(),
    );
    let moved: BTreeMap<BuildingId, f64> = pads
        .iter()
        .map(|&(n, metres, _, _)| (BuildingId::Way(n), metres))
        .collect();
    told_in(
        &plan,
        &sites,
        &built,
        &Beside {
            pads: moved,
            ..Beside::default()
        },
    )
}

#[test]
fn a_pad_is_told_from_ten_centimetres_below_its_limit() {
    // MOVE_MAX_M is 2.5 m: 2.4 m of it is where the finding starts, 2.39 m is not told
    let at_limit = pad_findings(&[(7, 2.45, Role::Main, false)]);
    let told_of_it = of_rule(&at_limit, Rule::BuildingPadAtLimit);
    assert_eq!(told_of_it.len(), 1, "{at_limit:?}");
    let message = &told_of_it[0].message;
    assert!(message.contains("moved by 2.45 m"), "{message}");
    assert!(message.contains("2.5 m is the most"), "{message}");
    assert!(message.contains("way/7"), "{message}");
    let just_below = pad_findings(&[(7, 2.39, Role::Main, false)]);
    assert!(
        of_rule(&just_below, Rule::BuildingPadAtLimit).is_empty(),
        "{just_below:?}"
    );
}

#[test]
fn a_landmark_may_be_moved_further_and_is_told_from_3_9_m() {
    let at_limit = pad_findings(&[(7, 3.95, Role::Landmark, false)]);
    let told_of_it = of_rule(&at_limit, Rule::BuildingPadAtLimit);
    assert_eq!(told_of_it.len(), 1, "{at_limit:?}");
    assert!(
        told_of_it[0].message.contains("4.0 m is the most"),
        "{at_limit:?}"
    );
    // 3.9 m is within a landmark's earth, and not within a house's
    let landmark_below = pad_findings(&[(7, 3.85, Role::Landmark, false)]);
    assert!(
        of_rule(&landmark_below, Rule::BuildingPadAtLimit).is_empty(),
        "{landmark_below:?}"
    );
    let house_at_3_85 = pad_findings(&[(7, 3.85, Role::Main, false)]);
    assert_eq!(
        of_rule(&house_at_3_85, Rule::BuildingPadAtLimit).len(),
        1,
        "{house_at_3_85:?}"
    );
}

#[test]
fn a_building_the_user_put_may_be_moved_like_a_landmark() {
    let at_limit = pad_findings(&[(7, 3.95, Role::Main, true)]);
    let told_of_it = of_rule(&at_limit, Rule::BuildingPadAtLimit);
    assert_eq!(told_of_it.len(), 1, "{at_limit:?}");
    assert!(
        told_of_it[0].message.contains("3.95 m"),
        "the user's building is told by how far it was moved"
    );
    assert!(
        of_rule(
            &pad_findings(&[(7, 3.85, Role::Main, true)]),
            Rule::BuildingPadAtLimit
        )
        .is_empty(),
        "the user's building is moved by 3.85 m"
    );
}

#[test]
fn the_pads_at_their_limit_are_one_finding_of_each_kind() {
    // two houses and a landmark, all at their limit: one finding for the houses, one for the landmark
    let found = pad_findings(&[
        (7, 2.45, Role::Main, false),
        (9, 2.41, Role::Main, false),
        (11, 3.95, Role::Landmark, false),
    ]);
    let told_of_it = of_rule(&found, Rule::BuildingPadAtLimit);
    assert_eq!(told_of_it.len(), 2, "{found:?}");
    // the order is the rule, then the id: the houses are told at way/7, the landmark at way/11
    assert!(told_of_it[0].message.contains("2.5 m"), "{found:?}");
    assert!(told_of_it[1].message.contains("4.0 m"), "{found:?}");
    // each of them names the buildings of its kind, and the one moved the most stands for them
    assert!(told_of_it[0].message.contains("way/7"), "{found:?}");
    assert!(told_of_it[0].message.contains("way/9"), "{found:?}");
    assert!(!told_of_it[0].message.contains("way/11"), "{found:?}");
    // a landmark and a building the user put share the 4 m
    let mixed = pad_findings(&[
        (7, 2.45, Role::Main, false),
        (9, 3.95, Role::Landmark, false),
        (11, 3.91, Role::Main, true),
    ]);
    let told_of_mixed = of_rule(&mixed, Rule::BuildingPadAtLimit);
    assert_eq!(told_of_mixed.len(), 2, "{mixed:?}");
    let landmark = told_of_mixed
        .iter()
        .find(|v| v.message.contains("4.0 m"))
        .unwrap_or_else(|| panic!("{mixed:?}"));
    assert!(landmark.message.contains("way/9"), "{mixed:?}");
    assert!(landmark.message.contains("way/11"), "{mixed:?}");
}

#[test]
fn the_pads_moved_the_most_are_named_first() {
    // seven houses at their limit: five of them are named, the ones moved the most first
    let found = pad_findings(&[
        (2, 2.48, Role::Main, false),
        (3, 2.46, Role::Main, false),
        (5, 2.47, Role::Main, false),
        (6, 2.41, Role::Main, false),
        (7, 2.45, Role::Main, false),
        (9, 2.49, Role::Main, false),
        (11, 2.44, Role::Main, false),
    ]);
    let told_of_it = of_rule(&found, Rule::BuildingPadAtLimit);
    assert_eq!(told_of_it.len(), 1, "{found:?}");
    let message = &told_of_it[0].message;
    assert!(message.contains("7 buildings"), "{message}");
    assert!(
        message.contains(
            "way/9 by 2.49 m, way/2 by 2.48 m, way/5 by 2.47 m, way/3 by 2.46 m, way/7 by 2.45 m"
        ),
        "{message}"
    );
    assert!(message.contains("and 2 more"), "{message}");
    assert!(!message.contains("way/11"), "{message}");
    // at the building moved the most, way/9, which stands sixth in the row
    assert_eq!(told_of_it[0].at, (120.0, 100.0), "{found:?}");
}

#[test]
fn a_tie_of_two_pads_is_told_at_the_lower_id() {
    let found = pad_findings(&[(9, 2.45, Role::Main, false), (3, 2.45, Role::Main, false)]);
    let told_of_it = of_rule(&found, Rule::BuildingPadAtLimit);
    assert_eq!(told_of_it.len(), 1, "{found:?}");
    // way/3 stands second in the row
    assert_eq!(told_of_it[0].at, (40.0, 100.0), "{found:?}");
    assert!(
        told_of_it[0]
            .message
            .contains("way/3 by 2.45 m, way/9 by 2.45 m"),
        "{found:?}"
    );
}

// --- building_category_without_model

#[test]
fn a_category_without_a_model_is_told_once_at_its_lowest_id() {
    let sites = vec![
        site(9, (100.0, 100.0), 10.0, 8.0, CHURCH),
        site(7, (140.0, 100.0), 10.0, 8.0, CHURCH),
        site(8, (180.0, 100.0), 10.0, 8.0, CHURCH),
    ];
    let dropped: Vec<(BuildingId, DropReason)> = sites
        .iter()
        .map(|site| (site.id, DropReason::NoModel))
        .collect();
    let plan = plan_of(
        &sites,
        vec![Role::Main; 3],
        vec![Some(Category::Church); 3],
        dropped.clone(),
    );
    let found = told(&plan, &sites, &built_of(Vec::new(), dropped));
    let told_of_it = of_rule(&found, Rule::BuildingCategoryWithoutModel);
    assert_eq!(told_of_it.len(), 1, "{found:?}");
    let message = &told_of_it[0].message;
    assert!(message.contains("3 buildings"), "{message}");
    assert!(message.contains("church"), "{message}");
    assert!(message.contains("way/7, way/8, way/9"), "{message}");
    // at the lowest id
    assert_eq!(
        told_of_it[0].at,
        (140.0, 100.0),
        "the finding is not at the lowest id"
    );
}

#[test]
#[expect(
    clippy::cast_precision_loss,
    reason = "the numbers of the ids of this test are small"
)]
fn a_category_names_at_most_five_ids() {
    let sites: Vec<Site> = (1..=7_i64)
        .map(|n| site(n, (10.0 + 20.0 * n as f64, 100.0), 10.0, 8.0, CHURCH))
        .collect();
    let dropped: Vec<(BuildingId, DropReason)> = sites
        .iter()
        .map(|site| (site.id, DropReason::NoModel))
        .collect();
    let plan = plan_of(
        &sites,
        vec![Role::Main; 7],
        vec![Some(Category::Church); 7],
        dropped.clone(),
    );
    let found = told(&plan, &sites, &built_of(Vec::new(), dropped));
    let told_of_it = of_rule(&found, Rule::BuildingCategoryWithoutModel);
    assert_eq!(told_of_it.len(), 1, "{found:?}");
    let message = &told_of_it[0].message;
    assert!(
        message.contains("way/1, way/2, way/3, way/4, way/5"),
        "{message}"
    );
    assert!(!message.contains("way/6"), "{message}");
    assert!(message.contains("and 2 more"), "{message}");
}

#[test]
fn a_dropped_building_of_a_category_with_a_model_is_no_finding() {
    let sites = vec![site(7, (100.0, 100.0), 10.0, 8.0, HOUSE)];
    let plan = plan_of(
        &sites,
        vec![Role::Main],
        vec![Some(Category::House)],
        vec![(BuildingId::Way(7), DropReason::NoRoom)],
    );
    let found = told(&plan, &sites, &built_of(Vec::new(), plan.dropped.clone()));
    assert!(
        of_rule(&found, Rule::BuildingCategoryWithoutModel).is_empty(),
        "{found:?}"
    );
}

// --- the words of a finding

#[test]
fn what_a_building_is_is_written_as_a_person_says_it() {
    // the article and the words of each category, as a finding tells them
    for (category, words) in [
        (Category::House, "a house"),
        (Category::Apartment, "an apartment block"),
        (Category::Office, "an office building"),
        (Category::Industrial, "an industrial building"),
        (Category::FireStation, "a fire station"),
        (Category::Station, "a railway station"),
        (Category::Church, "a church"),
        (Category::Special, "a building"),
    ] {
        let sites = vec![site(7, (100.0, 100.0), 10.0, 8.0, HOUSE)];
        let plan = plan_of(
            &sites,
            vec![Role::Landmark],
            vec![Some(category)],
            vec![(BuildingId::Way(7), DropReason::NoHeight)],
        );
        let found = told(&plan, &sites, &built_of(Vec::new(), plan.dropped.clone()));
        let told_of_it = of_rule(&found, Rule::LandmarkDropped);
        assert_eq!(told_of_it.len(), 1, "{category:?}: {found:?}");
        let message = &told_of_it[0].message;
        assert!(
            message.contains(&format!("({words})")),
            "{category:?}: {message}"
        );
    }
}

#[test]
fn a_wanted_building_that_is_no_landmark_is_told_as_wanted() {
    // the plan gives a building the user wants back the role of a landmark: the finding says what it is
    let sites = vec![site(7, (100.0, 100.0), 10.0, 8.0, HOUSE)];
    let plan = plan_of(
        &sites,
        vec![Role::Landmark],
        vec![Some(Category::House)],
        vec![(BuildingId::Way(7), DropReason::NoRoom)],
    );
    let mut user = UserSites::default();
    user.by_id.insert(BuildingId::Way(7), UserSite::Wanted);
    let found = told_in(
        &plan,
        &sites,
        &built_of(Vec::new(), plan.dropped.clone()),
        &Beside {
            user,
            ..Beside::default()
        },
    );
    let told_of_it = of_rule(&found, Rule::LandmarkDropped);
    assert_eq!(told_of_it.len(), 1, "{found:?}");
    let message = &told_of_it[0].message;
    assert!(!message.contains("landmark"), "{message}");
    assert!(message.contains("way/7"), "{message}");
    assert!(message.contains("(a house)"), "{message}");
    assert!(message.contains("that you want back"), "{message}");
    assert!(message.contains("no room"), "{message}");
}

#[test]
fn a_building_without_a_model_says_what_is_missing() {
    // a palace is built of the models of its parts: the landmark and the finding of the category say so
    let sites = vec![site(7, (100.0, 100.0), 10.0, 8.0, HOUSE)];
    let plan = plan_of(
        &sites,
        vec![Role::Landmark],
        vec![Some(Category::Palace)],
        vec![(BuildingId::Way(7), DropReason::NoModel)],
    );
    let found = told(&plan, &sites, &built_of(Vec::new(), plan.dropped.clone()));
    let told_of_it = of_rule(&found, Rule::LandmarkDropped);
    assert_eq!(told_of_it.len(), 1, "{found:?}");
    let lines = "no model of the parts of a palace";
    assert!(told_of_it[0].message.contains(lines), "{found:?}");
    let by_category = of_rule(&found, Rule::BuildingCategoryWithoutModel);
    assert_eq!(by_category.len(), 1, "{found:?}");
    assert!(by_category[0].message.contains(lines), "{found:?}");
}

#[test]
fn a_ruin_gets_no_model_at_all() {
    // the install is not missing a model: a ruin that was no castle is given none on purpose (design 6.2), so it is no
    // finding of its category and says what is true instead
    let sites = vec![site(7, (100.0, 100.0), 10.0, 8.0, HOUSE)];
    let plan = plan_of(
        &sites,
        vec![Role::Landmark],
        vec![Some(Category::Special)],
        vec![(BuildingId::Way(7), DropReason::NoModel)],
    );
    let found = told(&plan, &sites, &built_of(Vec::new(), plan.dropped.clone()));
    let told_of_it = of_rule(&found, Rule::LandmarkDropped);
    assert_eq!(told_of_it.len(), 1, "{found:?}");
    let message = &told_of_it[0].message;
    assert!(
        message.contains("a ruin that was no castle gets no model"),
        "{message}"
    );
    assert!(!message.contains("in the install"), "{message}");
    // the report keeps it as `no_model`, the findings do not name its category
    assert!(
        of_rule(&found, Rule::BuildingCategoryWithoutModel).is_empty(),
        "{found:?}"
    );
}

#[test]
fn a_station_without_a_model_is_missing_one_like_any_other() {
    let sites = vec![site(7, (100.0, 100.0), 10.0, 8.0, HOUSE)];
    let plan = plan_of(
        &sites,
        vec![Role::Landmark],
        vec![Some(Category::Station)],
        vec![(BuildingId::Way(7), DropReason::NoModel)],
    );
    let found = told(&plan, &sites, &built_of(Vec::new(), plan.dropped.clone()));
    assert_eq!(
        of_rule(&found, Rule::BuildingCategoryWithoutModel).len(),
        1,
        "{found:?}"
    );
}

// --- building_model_missing

#[test]
fn a_model_that_no_archive_has_is_told_for_a_building_on_the_map() {
    let sites = vec![site(7, (100.0, 100.0), 10.0, 8.0, HOUSE)];
    let plan = plan_of(
        &sites,
        vec![Role::Main],
        vec![Some(Category::House)],
        vec![],
    );
    let mut user = UserSites::default();
    user.missing
        .push((BuildingId::Way(7), "gone.p3d".to_string()));
    // and one of a building that OpenStreetMap has no more: no place on the map, so no finding
    user.missing
        .push((BuildingId::Way(99), "gone.p3d".to_string()));
    let built = built_of(
        vec![placed_there(
            BuildingId::Way(7),
            (100.0, 100.0),
            "house.p3d",
            false,
        )],
        Vec::new(),
    );
    let found = told_in(
        &plan,
        &sites,
        &built,
        &Beside {
            user,
            ..Beside::default()
        },
    );
    let told_of_it = of_rule(&found, Rule::BuildingModelMissing);
    assert_eq!(told_of_it.len(), 1, "{found:?}");
    let message = &told_of_it[0].message;
    assert!(message.contains("way/7"), "{message}");
    assert!(message.contains("gone.p3d"), "{message}");
    assert!(message.contains("chosen anew"), "{message}");
}

#[test]
fn a_wanted_building_that_openstreetmap_has_no_more_is_no_finding() {
    let sites = vec![site(7, (100.0, 100.0), 10.0, 8.0, HOUSE)];
    let plan = plan_of(
        &sites,
        vec![Role::Main],
        vec![Some(Category::House)],
        vec![],
    );
    let mut user = UserSites::default();
    user.by_id.insert(BuildingId::Way(99), UserSite::Wanted);
    let found = told_in(
        &plan,
        &sites,
        &built_of(Vec::new(), Vec::new()),
        &Beside {
            user,
            ..Beside::default()
        },
    );
    assert!(found.is_empty(), "{found:?}");
}

// --- building_step

fn step_findings(step: f64, gap: f64) -> Vec<Violation> {
    let mut building = placed_there(BuildingId::Way(7), (100.0, 100.0), "house.p3d", true);
    building.step_m = step;
    building.gap_m = gap;
    let sites = vec![site(7, (100.0, 100.0), 10.0, 6.0, HOUSE)];
    let plan = plan_of(
        &sites,
        vec![Role::Main],
        vec![Some(Category::House)],
        vec![],
    );
    let built = built_of(vec![building], Vec::new());
    told(&plan, &sites, &built)
}

#[test]
fn a_step_of_the_users_building_is_told_above_fourty_centimetres() {
    // 0.40 m is the highest step a model's own stairs may leave, 0.41 m is told
    let at_limit = step_findings(0.41, 0.0);
    let told_of_it = of_rule(&at_limit, Rule::BuildingStep);
    assert_eq!(told_of_it.len(), 1, "{at_limit:?}");
    assert!(told_of_it[0].message.contains("0.41 m"), "{at_limit:?}");
    assert!(
        told_of_it[0].message.contains("where the user put it"),
        "{at_limit:?}"
    );
    let just_below = step_findings(0.4, 0.0);
    assert!(
        of_rule(&just_below, Rule::BuildingStep).is_empty(),
        "{just_below:?}"
    );
}

#[test]
fn a_gap_under_the_foundation_is_told_above_five_centimetres() {
    let at_limit = step_findings(0.0, 0.06);
    assert_eq!(
        of_rule(&at_limit, Rule::BuildingStep).len(),
        1,
        "{at_limit:?}"
    );
    assert!(at_limit[0].message.contains("0.06 m"), "{at_limit:?}");
    assert!(
        of_rule(&step_findings(0.0, 0.05), Rule::BuildingStep).is_empty(),
        "0.05 m of a gap is no finding"
    );
}

#[test]
fn the_ground_under_the_users_building_is_told_as_a_step() {
    let building = placed_there(BuildingId::Way(7), (100.0, 100.0), "house.p3d", true);
    let sites = vec![site(7, (100.0, 100.0), 10.0, 6.0, HOUSE)];
    let plan = plan_of(
        &sites,
        vec![Role::Main],
        vec![Some(Category::House)],
        vec![],
    );
    let built = built_of(vec![building], Vec::new());
    let faults = [(
        BuildingId::Way(7),
        Fault::Ground(GroundFault::Hanging { gap_m: 0.9 }),
    )];
    let found = told_in(
        &plan,
        &sites,
        &built,
        &Beside {
            faults: faults.to_vec(),
            ..Beside::default()
        },
    );
    let told_of_it = of_rule(&found, Rule::BuildingStep);
    assert_eq!(told_of_it.len(), 1, "{found:?}");
    assert!(
        told_of_it[0]
            .message
            .contains("a foundation 0.90 m in the air"),
        "{found:?}"
    );
    // the user's own ground is no bug of Náves
    assert!(of_rule(&found, Rule::BuildingCheck).is_empty(), "{found:?}");
}

// --- building_check

#[test]
fn a_building_of_ours_that_stands_wrong_is_a_bug_and_asks_for_a_report() {
    let building = placed_there(BuildingId::Way(7), (100.0, 100.0), "house.p3d", false);
    let sites = vec![site(7, (100.0, 100.0), 10.0, 6.0, HOUSE)];
    let plan = plan_of(
        &sites,
        vec![Role::Main],
        vec![Some(Category::House)],
        vec![],
    );
    let built = built_of(vec![building], Vec::new());
    let faults = [(BuildingId::Way(7), Fault::Overlap(BuildingId::Way(8)))];
    let found = told_in(
        &plan,
        &sites,
        &built,
        &Beside {
            faults: faults.to_vec(),
            ..Beside::default()
        },
    );
    let told_of_it = of_rule(&found, Rule::BuildingCheck);
    assert_eq!(told_of_it.len(), 1, "{found:?}");
    let message = &told_of_it[0].message;
    assert!(message.contains("overlaps the building way/8"), "{message}");
    assert!(message.contains("bug of Náves"), "{message}");
    assert!(message.contains("report"), "{message}");
    // the fault in plain words, not as it is written in the code
    assert!(!message.contains("Overlap"), "{message}");
}

#[test]
fn a_building_the_user_put_that_stands_on_something_is_told_with_other_words() {
    let building = placed_there(BuildingId::Way(7), (100.0, 100.0), "house.p3d", true);
    let sites = vec![site(7, (100.0, 100.0), 10.0, 6.0, HOUSE)];
    let plan = plan_of(
        &sites,
        vec![Role::Main],
        vec![Some(Category::House)],
        vec![],
    );
    let built = built_of(vec![building], Vec::new());
    let faults = [(
        BuildingId::Way(7),
        Fault::On(naves_core::buildings::Obstacle::Water),
    )];
    let found = told_in(
        &plan,
        &sites,
        &built,
        &Beside {
            faults: faults.to_vec(),
            ..Beside::default()
        },
    );
    let told_of_it = of_rule(&found, Rule::BuildingCheck);
    assert_eq!(told_of_it.len(), 1, "{found:?}");
    let message = &told_of_it[0].message;
    assert!(
        message.contains("stands where the user put it"),
        "{message}"
    );
    assert!(message.contains("too near water"), "{message}");
    assert!(!message.contains("bug of Náves"), "{message}");
}

#[test]
fn two_faults_of_one_building_are_one_finding() {
    let first = placed_there(BuildingId::Way(7), (100.0, 100.0), "palace_a.p3d", false);
    let mut second = placed_there(BuildingId::Way(7), (120.0, 100.0), "palace_b.p3d", false);
    second.slot = 1;
    let sites = vec![site(7, (110.0, 100.0), 30.0, 6.0, HOUSE)];
    let plan = plan_of(
        &sites,
        vec![Role::Main],
        vec![Some(Category::Palace)],
        vec![],
    );
    let built = built_of(vec![first, second], Vec::new());
    let faults = [
        (
            BuildingId::Way(7),
            Fault::Ground(GroundFault::Buried { over_m: 0.4 }),
        ),
        (BuildingId::Way(7), Fault::Overlap(BuildingId::Way(8))),
    ];
    let found = told_in(
        &plan,
        &sites,
        &built,
        &Beside {
            faults: faults.to_vec(),
            ..Beside::default()
        },
    );
    assert_eq!(of_rule(&found, Rule::BuildingCheck).len(), 1, "{found:?}");
}

// --- the whole list

#[test]
fn nothing_to_tell_of_nothing() {
    let sites: Vec<Site> = Vec::new();
    let plan = plan_of(&sites, Vec::new(), Vec::new(), Vec::new());
    let found = told(&plan, &sites, &built_of(Vec::new(), Vec::new()));
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn the_order_does_not_depend_on_the_order_of_the_input() {
    let sites = vec![
        site(9, (10.0, 100.0), 10.0, 8.0, CHURCH),
        site(7, (60.0, 100.0), 10.0, 8.0, CHURCH),
        site(8, (110.0, 100.0), 10.0, 8.0, HOUSE),
        site(5, (160.0, 100.0), 10.0, 8.0, HOUSE),
    ];
    let dropped: Vec<(BuildingId, DropReason)> = vec![
        (BuildingId::Way(9), DropReason::NoModel),
        (BuildingId::Way(7), DropReason::NoModel),
        (BuildingId::Way(5), DropReason::NoRoom),
    ];
    let plan = plan_of(
        &sites,
        vec![Role::Main, Role::Landmark, Role::Main, Role::Landmark],
        vec![
            Some(Category::Church),
            Some(Category::Church),
            Some(Category::House),
            Some(Category::House),
        ],
        dropped.clone(),
    );
    let mut buildings = vec![
        placed_there(BuildingId::Way(8), (110.0, 100.0), "house.p3d", false),
        placed_there(BuildingId::Way(5), (160.0, 100.0), "house.p3d", false),
    ];
    let faults = [
        (BuildingId::Way(8), Fault::Overlap(BuildingId::Way(5))),
        (
            BuildingId::Way(5),
            Fault::On(naves_core::buildings::Obstacle::Lot),
        ),
    ];
    let forward = told_in(
        &plan,
        &sites,
        &built_of(buildings.clone(), dropped.clone()),
        &Beside {
            faults: faults.to_vec(),
            ..Beside::default()
        },
    );
    // the same, backwards
    buildings.reverse();
    let mut back_dropped = dropped.clone();
    back_dropped.reverse();
    let mut back_faults = faults.to_vec();
    back_faults.reverse();
    let backward = told_in(
        &plan,
        &sites,
        &built_of(buildings, back_dropped),
        &Beside {
            faults: back_faults,
            ..Beside::default()
        },
    );
    assert_eq!(forward, backward, "the order of the input counts");
    // and the rules come in their own order, each with its ids in the order of the ids
    let rules: Vec<Rule> = forward.iter().map(|violation| violation.rule).collect();
    let mut sorted = rules.clone();
    sorted.sort_unstable();
    assert_eq!(rules, sorted, "{forward:#?}");
}

#[test]
fn what_a_finding_says_is_no_warning_any_more() {
    // the build's warnings and the findings of the buildings are read in one place: nothing is told twice
    let sites = vec![site(7, (100.0, 100.0), 10.0, 8.0, HOUSE)];
    let plan = plan_of(
        &sites,
        vec![Role::Main],
        vec![Some(Category::House)],
        vec![],
    );
    let mut user = UserSites::default();
    user.missing
        .push((BuildingId::Way(7), "gone.p3d".to_string()));
    let found = told_in(
        &plan,
        &sites,
        &built_of(Vec::new(), Vec::new()),
        &Beside {
            user,
            ..Beside::default()
        },
    );
    assert_eq!(
        of_rule(&found, Rule::BuildingModelMissing).len(),
        1,
        "{found:?}"
    );
    assert_eq!(
        found.len(),
        1,
        "one finding, and no second telling: {found:?}"
    );
}

/// The sites by id, for a test that looks one up.
#[expect(dead_code, reason = "not every test needs it")]
fn by_id(sites: &[Site]) -> BTreeMap<BuildingId, &Site> {
    sites.iter().map(|site| (site.id, site)).collect()
}
