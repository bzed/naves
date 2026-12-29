// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The two steps of the buildings stage: which buildings stand and as what and what that does to the roads (design 6.4
//! to 6.6 of the buildings, `plan`), and where they stand and how high (6.7 to 6.9, `place`).
//!
//! Positions are metres east and north of the south-west corner of the map. The map is 2048 m a side at 1:1, where a
//! real metre is a map metre.

#![expect(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "test code; failing loudly is the point, and the numbers are small"
)]

use std::collections::BTreeMap;

use naves_core::buildings::network::{Extent, RoadRule, StreetClass, street_classes};
use naves_core::buildings::{
    BuildingId, BuildingModel, BuildingPlan, BuildingsBuilt, Built, Category, DropReason, Entrance,
    EntranceKind, Fault, Ground, GroupKind, MOVE_MAX_LANDMARK_M, Obstacle, PlaceInput, Placed,
    PlacedBuilding, PlanInput, REACH_M, ReadSites, Role, Site, SkippedSites, UserSite, UserSites,
    check_built, place, plan,
};
use naves_core::features::{Feature, Source, classify, small_streets};
use naves_core::flat::{Point, Rect, overlap_area};
use naves_core::heightmap::Heightmap;
use naves_core::osm::{OsmWay, OsmWays};
use naves_core::project::{BuildingSettings, Scale};
use naves_core::roadnet::{RoadGraph, build_graph, stretch_ways};
use naves_core::stop::{Stop, Stopped};
use naves_core::surround::{BuiltLine, KeepKind, LineKind, Outline, Surroundings};

#[path = "common/buildings.rs"]
mod buildings;

use buildings::{kept, site, tags_of};

const MAP_M: f64 = 2048.0;
const CELL_M: f32 = 4.0;
const EAST: Point = (1.0, 0.0);
const NORTH: Point = (0.0, 1.0);
const SOUTH: Point = (0.0, -1.0);
const HOUSE: &[(&str, &str)] = &[("building", "yes")];

/// A model of `width` by `depth` metres whose rectangle is around its zero, its long side east, with a door in the
/// middle of its south side.
fn house_model(path: &str, category: Category, width: f64, depth: f64) -> BuildingModel {
    let (a, b) = (width / 2.0, depth / 2.0);
    BuildingModel {
        path: path.to_string(),
        shape: naves_core::buildings::Shape {
            rect: Rect {
                centre: (0.0, 0.0),
                along: EAST,
                half: (a, b),
            },
            outline: vec![(-a, -b), (a, -b), (a, b), (-a, b)],
            height: 6.0,
            depth: 1.8,
            floor: Some(0.1),
            entrances: vec![Entrance {
                at: (0.0, -b),
                dir: SOUTH,
                width: 1.2,
                sill: 0.1,
                stairs: false,
                kind: EntranceKind::Door,
            }],
            enterable: true,
        },
        category,
        style: naves_core::buildings::Style::Any,
        weight: 1.0,
        storeys: 1,
        palace: None,
        usage: Vec::new(),
        loot: false,
        archive: "a.pbo".to_string(),
    }
}

/// A terrain of [`MAP_M`] a side whose height is `height` of the place in metres.
fn terrain(height: impl Fn(f64, f64) -> f64) -> Heightmap {
    buildings::terrain(MAP_M as f32, CELL_M, height)
}

fn flat(height: f64) -> Heightmap {
    terrain(|_, _| height)
}

/// The models a test needs: one for each category a building of it may get.
fn models() -> Vec<BuildingModel> {
    vec![
        house_model("house.p3d", Category::House, 10.0, 8.0),
        house_model("barn.p3d", Category::Barn, 14.0, 10.0),
        house_model("workshop.p3d", Category::Workshop, 11.0, 9.0),
        house_model("shed.p3d", Category::Shed, 6.0, 5.0),
        house_model("hut.p3d", Category::Hut, 7.0, 6.0),
    ]
}

/// The same model with its rectangle off its zero, as many models of the game have it.
fn off_centre(mut model: BuildingModel) -> BuildingModel {
    let (a, b) = model.shape.rect.half;
    let (x, z) = (3.0, -2.0);
    model.shape.rect.centre = (x, z);
    model.shape.outline = vec![
        (x - a, z - b),
        (x + a, z - b),
        (x + a, z + b),
        (x - a, z + b),
    ];
    model
}

/// The same site, inside the farmyard `number`.
fn in_farmyard(mut site: Site, number: usize) -> Site {
    site.around = Some(naves_core::buildings::Landuse::Farmyard);
    site.farmyard = Some(number);
    site
}

/// What `plan` is given.
struct Bed {
    read: ReadSites,
    models: Vec<BuildingModel>,
    user: UserSites,
    ways: Vec<OsmWay>,
    features: Vec<Feature>,
    graph: RoadGraph,
    classes: BTreeMap<i64, StreetClass>,
    map: Heightmap,
    fixed: Vec<bool>,
    around: Surroundings,
    scale: Scale,

    settings: BuildingSettings,
}

impl Bed {
    /// An empty map at 1:1, flat.
    fn new() -> Bed {
        let map = flat(100.0);
        Bed {
            read: ReadSites {
                sites: Vec::new(),
                skipped: SkippedSites::default(),
            },
            models: models(),
            user: UserSites::default(),
            ways: Vec::new(),
            features: Vec::new(),
            graph: build_graph(&[]),
            classes: BTreeMap::new(),
            fixed: vec![false; map.h.len()],
            map,
            around: Surroundings::default(),
            scale: Scale {
                horizontal: 1.0,
                height: 1.0,
            },
            settings: BuildingSettings {
                enabled: true,
                density: 0.155,
                seed: 0,
            },
        }
    }

    /// The building of `n` at `at`, a house without a deciding tag.
    fn house(&mut self, n: i64, at: Point, width: f64, depth: f64) -> &mut Bed {
        self.read.sites.push(site(n, at, width, depth, HOUSE));
        self
    }

    /// The building of `n` with its own tags.
    fn tagged(
        &mut self,
        n: i64,
        at: Point,
        width: f64,
        depth: f64,
        tags: &[(&str, &str)],
    ) -> &mut Bed {
        self.read.sites.push(site(n, at, width, depth, tags));
        self
    }

    /// A road of way `way` along `points`, as the build's graph and as the roads of `place` see it.
    fn road(&mut self, way: i64, highway: &str, points: &[(f64, f64)]) -> &mut Bed {
        let tags = tags_of(&[("highway", highway)]);
        let nodes: Vec<i64> = (0..points.len())
            .map(|i| way * 100 + i64::try_from(i).unwrap_or(0))
            .collect();
        self.ways.push(OsmWay {
            id: way,
            tags: tags.clone(),
            nodes: nodes.clone(),
            points: points.to_vec(),
        });
        self.features.push(Feature {
            id: format!("osm/way/{way}/0"),
            way_id: way,
            source: Source::Osm,
            kind: classify(&tags).expect("a road"),
            points: points.to_vec(),
            nodes,
        });
        small_streets(&mut self.features);
        let half = if highway == "service" { 3.0 } else { 3.5 };
        self.around.kept.push(kept(
            KeepKind::Road,
            Outline::Strip {
                line: points.to_vec(),
                half_m: half,
            },
        ));
        self.around.lines.push(BuiltLine {
            id: format!("osm/way/{way}"),
            kind: LineKind::Road,
            original: points.to_vec(),
            built: vec![points.to_vec()],
            half_width_m: half,
            unpaved: false,
            main: false,
        });
        self.classes = street_classes(&OsmWays {
            ways: self.ways.clone(),
            skipped: 0,
        });
        self.graph = build_graph(&self.features);
        self
    }

    /// A driveway of way `way` with `nodes` along `points`: a painted path, in no road graph and in no obstacle. A node
    /// it shares with a road is where one gets onto it.
    fn driveway(&mut self, way: i64, nodes: &[i64], points: &[(f64, f64)]) -> &mut Bed {
        let tags = tags_of(&[("highway", "service"), ("service", "driveway")]);
        self.ways.push(OsmWay {
            id: way,
            tags: tags.clone(),
            nodes: nodes.to_vec(),
            points: points.to_vec(),
        });
        self.features.push(Feature {
            id: format!("osm/way/{way}/0"),
            way_id: way,
            source: Source::Osm,
            kind: classify(&tags).expect("a driveway"),
            points: points.to_vec(),
            nodes: nodes.to_vec(),
        });
        self.classes = street_classes(&OsmWays {
            ways: self.ways.clone(),
            skipped: 0,
        });
        self
    }

    fn plan(&self) -> BuildingPlan<'_> {
        plan(&PlanInput {
            sites: &self.read,
            graph: &self.graph,
            classes: &self.classes,
            features: &self.features,
            lots: &[],
            models: &self.models,
            user: &self.user,
            settings: &self.settings,
            scale: &self.scale,
            cell_m: f64::from(CELL_M),
        })
    }

    fn place<'s>(
        &'s self,
        plan: &'s BuildingPlan<'s>,
        stop: &Stop,
    ) -> Result<BuildingsBuilt, Stopped> {
        place(&PlaceInput {
            plan,
            sites: &self.read,
            models: &self.models,
            around: &self.around,
            base: &self.map,
            fixed: &self.fixed,
            map_m: MAP_M,
            stop,
        })
    }

    /// The plan and the placing in one, not stopped.
    fn built(&self) -> (BuildingPlan<'_>, BuildingsBuilt) {
        let plan = self.plan();
        let built = self.place(&plan, &Stop::NEVER).expect("not stopped");
        (plan, built)
    }

    /// The category of each site the plan chose, `None` for the ones it did not.
    fn categories(&self, plan: &BuildingPlan<'_>) -> Vec<Option<Category>> {
        (0..self.read.sites.len())
            .map(|i| plan.chosen[i].as_ref().map(|chosen| chosen.category))
            .collect()
    }
}

/// The buildings of `id` in what stands.
fn placed(built: &BuildingsBuilt, id: BuildingId) -> Vec<&PlacedBuilding> {
    built
        .buildings
        .iter()
        .filter(|building| building.id == id)
        .collect()
}

/// Why `id` was dropped.
fn why_dropped(built: &BuildingsBuilt, id: BuildingId) -> Option<DropReason> {
    built
        .dropped
        .iter()
        .find(|(dropped, _)| *dropped == id)
        .map(|(_, why)| *why)
}

// --- plan

#[test]
fn the_buildings_of_a_village_are_chosen() {
    let mut bed = Bed::new();
    // the density of the official maps; nine houses in a row along the road, which is a village
    bed.settings.density = 0.9;
    bed.road(1, "service", &[(1020.0, 1000.0), (1300.0, 1000.0)]);
    for i in 0..9_i64 {
        bed.house(i + 1, (1040.0 + 25.0 * i as f64, 1016.0), 10.0, 8.0);
    }
    let plan = bed.plan();
    let village = plan
        .groups
        .iter()
        .find(|group| group.kind == GroupKind::Village)
        .expect("a village");
    assert_eq!(village.members.len(), 9);
    // every one of them is chosen, and the sides are those of the road
    for member in &village.members {
        assert!(
            plan.chosen[*member].is_some(),
            "a village building was not chosen"
        );
        assert!(
            plan.feet[*member].is_some(),
            "a village building has no side of the road"
        );
    }
    assert_eq!(plan.dropped, Vec::new());
    // and the service road they stand at stays, with a building of them at it
    assert_eq!(
        plan.changes.stretches,
        BTreeMap::new(),
        "a road of the village changed"
    );
    assert_eq!(plan.changes.driveways, BTreeMap::new());
}

#[test]
fn the_dwelling_of_a_farm_is_the_largest_and_only_one() {
    let mut bed = Bed::new();
    bed.house(1, (1000.0, 1000.0), 40.0, 1.0);
    bed.house(2, (1030.0, 1000.0), 20.0, 5.0);
    bed.house(3, (1060.0, 1000.0), 20.0, 10.0);
    let plan = bed.plan();
    let group = plan.groups.first().expect("a group");
    assert_eq!(group.kind, GroupKind::Farm);
    let categories = bed.categories(&plan);
    // the largest building is the dwelling; the others are a workshop and a shed by size
    assert_eq!(
        categories,
        [
            Some(Category::Shed),
            Some(Category::Workshop),
            Some(Category::House)
        ]
    );
}

#[test]
fn each_farmyard_of_a_town_has_its_dwelling() {
    let mut bed = Bed::new();
    // a town: 63 buildings 40 m apart in a grid, chained into one group
    let mut n = 1_i64;
    for row in 0..7 {
        for col in 0..9 {
            let at = (
                1060.0 + 40.0 * f64::from(col),
                1060.0 + 40.0 * f64::from(row),
            );
            // two farmyards hold two houses each
            let yard = match (row, col) {
                (0, 0 | 1) => Some(0),
                (1, 0 | 1) => Some(1),
                _ => None,
            };
            let mut site = site(n, at, 20.0, 10.0, HOUSE);
            if let Some(number) = yard {
                site = in_farmyard(site, number);
            }
            bed.read.sites.push(site);
            n += 1;
        }
    }
    // a building the user wants back is chosen in a town too, and shows what the plan made of it
    for way in [1_i64, 2, 10] {
        bed.user
            .by_id
            .insert(BuildingId::Way(way), UserSite::Wanted);
    }
    let plan = bed.plan();
    let town = plan
        .groups
        .iter()
        .find(|group| group.kind == GroupKind::Town)
        .expect("a town");
    assert_eq!(town.members.len(), 63);
    let categories = bed.categories(&plan);
    // one of the two buildings of the first farmyard is its dwelling, not both
    let first = [categories[0], categories[1]];
    assert_eq!(
        first
            .iter()
            .filter(|one| **one == Some(Category::House))
            .count(),
        1,
        "one dwelling per farmyard: {first:?}"
    );
    // and the second farmyard has one as well
    assert_eq!(
        categories[9],
        Some(Category::House),
        "the second farmyard has no dwelling"
    );
    // and the town is chosen as its density allows: every site is chosen or dropped, and none for "not yet"
    for (i, site) in bed.read.sites.iter().enumerate() {
        assert!(
            plan.chosen[i].is_some() || plan.dropped.iter().any(|(id, _)| *id == site.id),
            "the building {i} is neither chosen nor dropped"
        );
    }
}

#[test]
fn a_tagged_house_is_the_dwelling() {
    // a farm whose tags make one of its buildings a house gets no second dwelling
    let mut bed = Bed::new();
    bed.tagged(1, (1000.0, 1000.0), 10.0, 8.0, &[("building", "house")]);
    bed.house(2, (1030.0, 1000.0), 20.0, 10.0);
    bed.house(3, (1060.0, 1000.0), 15.0, 10.0);
    let plan = bed.plan();
    assert_eq!(
        bed.categories(&plan),
        [
            Some(Category::House),
            Some(Category::Barn),
            Some(Category::Barn)
        ],
        "the largest building was made a house although the farm has one"
    );
    // a lone building on a farmyard is its dwelling, as its tags say nothing
    let mut bed = Bed::new();
    bed.read
        .sites
        .push(in_farmyard(site(1, (1000.0, 1000.0), 20.0, 10.0, HOUSE), 0));
    let plan = bed.plan();
    assert_eq!(bed.categories(&plan), [Some(Category::House)]);
}

#[test]
fn the_lane_of_a_farm_is_gravel() {
    let mut bed = Bed::new();
    // a service road that ends at a farm, and nothing beyond it
    bed.road(1, "service", &[(900.0, 1000.0), (1050.0, 1000.0)]);
    bed.house(1, (1060.0, 1010.0), 10.0, 8.0);
    bed.house(2, (1075.0, 1010.0), 12.0, 8.0);
    bed.house(3, (1060.0, 1025.0), 8.0, 6.0);
    let plan = bed.plan();
    let gravelled: Vec<i64> = plan
        .changes
        .stretches
        .iter()
        .filter(|(_, change)| change.gravel == Some(RoadRule::FarmRoad))
        .flat_map(|(id, _)| stretch_ways(id))
        .collect();
    assert_eq!(gravelled, [1], "the lane of the farm is no gravel");
}

#[test]
fn a_wanted_building_in_a_village_is_placed() {
    let mut bed = Bed::new();
    for i in 0..9_i64 {
        bed.house(i + 1, (1000.0 + 25.0 * i as f64, 1000.0), 10.0, 8.0);
    }
    bed.user.by_id.insert(BuildingId::Way(5), UserSite::Wanted);
    let (plan, built) = bed.built();
    let chosen = plan.chosen[4].as_ref().expect("the wanted one is chosen");
    assert_eq!(chosen.role, Role::Landmark, "a wish counts like a landmark");
    assert_eq!(placed(&built, BuildingId::Way(5)).len(), 1);
    // the rest of the village is chosen or left out for the density, and nothing else
    assert!(
        plan.dropped
            .iter()
            .all(|(_, why)| *why == DropReason::Density),
        "{:?}",
        plan.dropped
    );
}

// --- place

#[test]
fn one_reach_of_60_m_for_every_building() {
    // Ruling 66: the maintainer was shown the figures of the example, where 81 % of the farm buildings stand at 60 m
    // and 67 % at 30 m. A landmark had 40 m of its own until Task 19b, fix round 1; there is one reach now
    assert_eq!(REACH_M.to_bits(), 60.0_f64.to_bits());
}

/// A ground at 100 m that rises 30 m from 2 m out to 45 m around `at` and stays at 130 m beyond it. No building finds
/// a height on the slope, every one beyond it, and nothing can be shaped there: every vertex is held.
fn rock_around(at: Point) -> Heightmap {
    terrain(move |x, y| {
        let away = (x - at.0).hypot(y - at.1);
        if away <= 2.0 {
            100.0
        } else {
            100.0 + 30.0 * ((away - 2.0) / 43.0).min(1.0)
        }
    })
}

/// The bed of a house at `at` whose ground takes it nowhere nearer than 45 m and nowhere further than 90 m.
fn bed_on_rock(at: Point) -> Bed {
    let mut bed = Bed::new();
    bed.map = rock_around(at);
    bed.fixed = vec![true; bed.map.h.len()];
    bed
}

#[test]
fn a_wished_building_is_spread_as_far_as_one_that_is_no_landmark() {
    // a wish asks for a building that the plan dropped, so it may not shorten its reach: the building would stay
    // dropped, and the wish would do nothing
    let at = (1000.0, 1000.0);
    let mut bed = bed_on_rock(at);
    bed.house(1, at, 10.0, 8.0);
    bed.user.by_id.insert(BuildingId::Way(1), UserSite::Wanted);
    let (plan, built) = bed.built();
    assert_eq!(
        plan.chosen[0].as_ref().map(|chosen| chosen.role),
        Some(Role::Landmark),
        "a wish counts like a landmark"
    );
    let stands = placed(&built, BuildingId::Way(1));
    assert_eq!(
        stands.len(),
        1,
        "the wished building stands nowhere: {:?}",
        why_dropped(&built, BuildingId::Way(1))
    );
    let moved = stands[0].moved_m;
    assert!(
        moved > 45.0 && moved <= REACH_M,
        "the wished building stands {moved:.2} m from its place"
    );
}

#[test]
fn a_landmark_reaches_as_far_as_a_single_building() {
    // a landmark is no further away than any other building since Task 19b, fix round 1: it finds the ground beyond the
    // rock where the wished building does, instead of being dropped at 40 m
    let at = (1000.0, 1000.0);
    let mut bed = bed_on_rock(at);
    bed.tagged(
        1,
        at,
        10.0,
        8.0,
        &[("building", "house"), ("historic", "yes")],
    );
    let (plan, built) = bed.built();
    assert_eq!(
        plan.chosen[0].as_ref().map(|chosen| chosen.role),
        Some(Role::Landmark),
        "a church or the like is a landmark"
    );
    let stands = placed(&built, BuildingId::Way(1));
    assert_eq!(
        stands.len(),
        1,
        "the landmark stands nowhere: {:?}",
        why_dropped(&built, BuildingId::Way(1))
    );
    let moved = stands[0].moved_m;
    assert!(
        moved > 45.0 && moved <= REACH_M,
        "the landmark stands {moved:.2} m from its place"
    );
}

#[test]
fn a_deleted_building_is_dropped_and_its_neighbour_takes_the_room() {
    let mut bed = Bed::new();
    // two on each other: one of them has to give way
    bed.house(1, (1000.0, 1000.0), 10.0, 8.0);
    bed.house(2, (1004.0, 1000.0), 10.0, 8.0);
    let (_, before) = bed.built();
    assert_eq!(placed(&before, BuildingId::Way(1)).len(), 1);
    assert_eq!(placed(&before, BuildingId::Way(2)).len(), 1);
    let pushed = placed(&before, BuildingId::Way(2))[0].moved_m;
    assert!(pushed > 0.0, "the second house did not make room");
    // the user takes the first one away: the second stands where it wanted to
    bed.user.by_id.insert(BuildingId::Way(1), UserSite::Gone);
    let (plan, after) = bed.built();
    assert!(plan.chosen[0].is_none(), "the deleted building is chosen");
    assert_eq!(
        why_dropped(&after, BuildingId::Way(1)),
        Some(DropReason::UserDeleted)
    );
    let alone = placed(&after, BuildingId::Way(2));
    assert_eq!(alone.len(), 1);
    assert!(
        alone[0].moved_m < 0.01,
        "the house moved {:.2} m: the room of the deleted one was not free",
        alone[0].moved_m
    );
}

#[test]
fn the_users_building_stands_where_it_was_put_and_the_others_make_room() {
    let mut bed = Bed::new();
    bed.house(1, (1000.0, 1000.0), 10.0, 8.0);
    bed.house(2, (1030.0, 1000.0), 12.0, 9.0);
    // the first is put where the second wants to stand
    let put_at = (1030.0, 1000.0);
    bed.user.by_id.insert(
        BuildingId::Way(1),
        UserSite::Put {
            at: put_at,
            yaw: 0.0,
            model: "house.p3d".to_string(),
        },
    );
    let (_, built) = bed.built();
    let mine = placed(&built, BuildingId::Way(1));
    assert_eq!(mine.len(), 1);
    assert!(mine[0].by_user, "it is not the user's building");
    assert_eq!(mine[0].at.0.to_bits(), put_at.0.to_bits());
    assert_eq!(mine[0].at.1.to_bits(), put_at.1.to_bits());
    assert_eq!(mine[0].moved_m.to_bits(), 0.0_f64.to_bits());
    // the neighbour makes room for it instead of standing on it
    let other = placed(&built, BuildingId::Way(2));
    assert_eq!(other.len(), 1, "the neighbour was dropped instead of moved");
    assert!(other[0].moved_m > 0.0, "the neighbour did not move");
    let (a, b) = (box_of(mine[0]), box_of(other[0]));
    assert!(
        overlap_area(&a, &b) < 0.01,
        "the two buildings overlap: {a:?} and {b:?}"
    );
    // nothing overlaps, and nothing stands on a road: there is no road here
    assert_eq!(
        check_built(&built, &bed.around, &bed.models, MAP_M),
        Vec::new()
    );
}

/// The box around the outline of a placed building.
fn box_of(building: &PlacedBuilding) -> Rect {
    let mut low = (f64::INFINITY, f64::INFINITY);
    let mut high = (f64::NEG_INFINITY, f64::NEG_INFINITY);
    for point in &building.outline {
        low = (low.0.min(point.0), low.1.min(point.1));
        high = (high.0.max(point.0), high.1.max(point.1));
    }
    Rect {
        centre: (f64::midpoint(low.0, high.0), f64::midpoint(low.1, high.1)),
        along: EAST,
        half: ((high.0 - low.0) / 2.0, (high.1 - low.1) / 2.0),
    }
}

#[test]
fn a_users_building_on_a_street_of_15_percent_stands() {
    let mut bed = Bed::new();
    // a street climbing 15 % to the north
    bed.map = terrain(|_, y| 100.0 + 0.15 * y);
    bed.road(1, "residential", &[(1000.0, 900.0), (1000.0, 1100.0)]);
    // the road holds the ground it lies on, and a house of the user on it may not move that
    let cell = f64::from(CELL_M);
    bed.fixed = (0..bed.map.h.len())
        .map(|i| {
            let size = bed.map.size as usize;
            let (col, row) = (i % size, i / size);
            let x = f64::from(u32::try_from(col).unwrap_or(0)) * cell;
            let y = f64::from(u32::try_from(row).unwrap_or(0)) * cell;
            (x - 1000.0).abs() <= 4.0 && (900.0..=1100.0).contains(&y)
        })
        .collect();
    // the user puts his house across the street, where the ground rises 2.4 m over the cells it stands on and the
    // street will not let go of any of it
    bed.house(1, (1000.0, 1000.0), 10.0, 8.0);
    bed.user.by_id.insert(
        BuildingId::Way(1),
        UserSite::Put {
            at: (1000.0, 1000.0),
            yaw: 0.0,
            model: "house.p3d".to_string(),
        },
    );
    let model = bed
        .models
        .iter()
        .find(|model| model.path == "house.p3d")
        .expect("a house")
        .clone();
    let (_, built) = bed.built();
    let mine = placed(&built, BuildingId::Way(1));
    assert_eq!(mine.len(), 1, "the user's building was dropped");
    assert!(mine[0].by_user);
    // no height fits the bounds without moving the held ground by more than a landmark may: it has to stand as it is
    let ground = Ground::new(&bed.map, &bed.fixed);
    let parts = [Placed {
        model: &model,
        at: mine[0].at,
        yaw: mine[0].yaw,
    }];
    assert!(
        ground.seat(&parts, MOVE_MAX_LANDMARK_M).is_err(),
        "the case does not reach seat_anyway"
    );
    // it stands where it was put, not one metre away
    assert_eq!(
        (mine[0].at.0.to_bits(), mine[0].at.1.to_bits()),
        (1000.0_f64.to_bits(), 1000.0_f64.to_bits())
    );
    assert_eq!(mine[0].moved_m.to_bits(), 0.0_f64.to_bits());
    // and the zero stands high enough that no ground shows above its floor
    let floor = model.shape.floor.expect("a floor");
    let (middle, half) = (box_of(mine[0]).centre, box_of(mine[0]).half);
    let mut highest = f64::NEG_INFINITY;
    let mut x = middle.0 - half.0;
    while x <= middle.0 + half.0 {
        let mut y = middle.1 - half.1;
        while y <= middle.1 + half.1 {
            highest = highest.max(built.heightmap.sample_game(x, y));
            y += 1.0;
        }
        x += 1.0;
    }
    assert!(
        highest <= mine[0].zero_m + floor,
        "the ground shows above the floor: {highest} over {}",
        mine[0].zero_m + floor
    );
    // what the ground costs is told, as it may stand with a step or a foundation in the air (design 6.9)
    assert!(mine[0].step_m >= 0.0 && mine[0].gap_m >= 0.0);
    // and nothing of the ground of the street itself moved
    for (i, fixed) in bed.fixed.iter().enumerate() {
        if *fixed {
            assert_eq!(
                built.heightmap.h[i].to_bits(),
                bed.map.h[i].to_bits(),
                "a held vertex moved"
            );
        }
    }
}

#[test]
fn a_users_model_outside_the_catalogue_moves_no_ground() {
    let mut bed = Bed::new();
    bed.map = terrain(|_, _| 100.0);
    bed.house(1, (1000.0, 1000.0), 10.0, 8.0);
    bed.user.by_id.insert(
        BuildingId::Way(1),
        UserSite::Put {
            at: (1000.0, 1000.0),
            yaw: 0.0,
            model: "dz/something_else.p3d".to_string(),
        },
    );
    let (_, built) = bed.built();
    let mine = placed(&built, BuildingId::Way(1));
    assert_eq!(mine.len(), 1, "the user's object was dropped");
    assert_eq!(mine[0].model, "dz/something_else.p3d");
    // the zero is the terrain there, and its outline is a square of 2 m
    assert_eq!(mine[0].zero_m.to_bits(), 100.0_f64.to_bits());
    let (a, b) = (box_of(mine[0]).half.0, box_of(mine[0]).half.1);
    assert_eq!(
        (a.to_bits(), b.to_bits()),
        (1.0_f64.to_bits(), 1.0_f64.to_bits())
    );
    // nothing of the ground changed, not even by a pad
    assert_eq!(built.earth.pads, 0, "the ground was shaped for it");
    for (i, height) in built.heightmap.h.iter().enumerate() {
        assert_eq!(height.to_bits(), bed.map.h[i].to_bits(), "a vertex moved");
    }
}

#[test]
fn the_parts_of_a_palace_have_slots_and_one_height() {
    let mut bed = Bed::new();
    bed.models = vec![
        palace_model("big_a.p3d", 20.0, 10.0),
        palace_model("big_b.p3d", 20.0, 10.5),
        palace_model("small.p3d", 22.0, 18.0),
    ];
    // 60 x 40 m of a stately castle: three big models in a row fit into its long side
    bed.tagged(
        1,
        (1000.0, 1000.0),
        60.0,
        40.0,
        &[("building", "castle"), ("castle_type", "stately")],
    );
    let (plan, built) = bed.built();
    assert_eq!(
        plan.chosen[0].as_ref().expect("chosen").category,
        Category::Palace
    );
    let parts = placed(&built, BuildingId::Way(1));
    assert!(parts.len() >= 2, "a palace is more than one model");
    let slots: Vec<u32> = parts.iter().map(|part| part.slot).collect();
    assert_eq!(slots, (0..slots.len() as u32).collect::<Vec<u32>>());
    // one zero for all its parts
    assert!(
        parts
            .iter()
            .all(|part| part.zero_m.to_bits() == parts[0].zero_m.to_bits()),
        "the parts have no common zero"
    );
    // and they stand beside each other, not on each other
    for (i, one) in parts.iter().enumerate() {
        for other in &parts[i + 1..] {
            assert!(overlap_area(&box_of(one), &box_of(other)) < 0.01);
        }
    }
}

/// A model that can be one part of a palace.
fn palace_model(path: &str, width: f64, depth: f64) -> BuildingModel {
    use naves_core::buildings::PalaceSize;
    let mut model = house_model(path, Category::RowHouse, width, depth);
    model.shape.rect.along = EAST;
    model.palace = Some(if width > 21.0 {
        PalaceSize::Small
    } else {
        PalaceSize::Big
    });
    model
}

#[test]
fn every_site_is_placed_or_dropped_once() {
    let mut bed = Bed::new();
    // a farm, a single house, a village that is not chosen yet, a church without a model of its category and a
    // building the user deleted
    bed.house(1, (1000.0, 1000.0), 10.0, 8.0);
    bed.house(2, (1030.0, 1000.0), 12.0, 8.0);
    bed.house(3, (1060.0, 1000.0), 8.0, 6.0);
    bed.house(4, (500.0, 500.0), 10.0, 8.0);
    for i in 0..9_i64 {
        bed.house(10 + i, (1500.0 + 25.0 * i as f64, 1000.0), 10.0, 8.0);
    }
    bed.tagged(30, (900.0, 900.0), 20.0, 12.0, &[("building", "church")]);
    let (plan, built) = bed.built();
    for site in &bed.read.sites {
        let stands = placed(&built, site.id);
        let times = built
            .dropped
            .iter()
            .filter(|(id, _)| *id == site.id)
            .count();
        assert!(
            stands.len() + times >= 1,
            "{:?} is neither placed nor dropped",
            site.id
        );
        assert!(times <= 1, "{:?} is dropped {times} times", site.id);
        assert!(
            stands.is_empty() || times == 0,
            "{:?} is placed and dropped at once",
            site.id
        );
    }
    // the church of a category without a model is dropped for that, and counted
    assert_eq!(
        why_dropped(&built, BuildingId::Way(30)),
        Some(DropReason::NoModel)
    );
    // and the plan's list is by id
    let mut sorted = plan.dropped.clone();
    sorted.sort_by_key(|(id, _)| *id);
    assert_eq!(plan.dropped, sorted);
    let mut buildings = built.buildings.clone();
    buildings.sort_by_key(|building| (building.id, building.slot));
    assert_eq!(built.buildings, buildings);
}

#[test]
fn fixed_ground_does_not_move() {
    let mut bed = Bed::new();
    // a gentle slope: the pad is flat only if the free vertices leave their ground
    bed.map = terrain(|x, y| 100.0 + 0.02 * x + 0.01 * y);
    // every second vertex holds: the pad may only use the others
    let size = bed.map.size as usize;
    bed.fixed = (0..bed.map.h.len())
        .map(|i| (i % size).is_multiple_of(2))
        .collect();
    bed.house(1, (1000.0, 1000.0), 10.0, 8.0);
    let (_, built) = bed.built();
    assert_eq!(placed(&built, BuildingId::Way(1)).len(), 1);
    let mut moved = 0;
    for (i, fixed) in bed.fixed.iter().enumerate() {
        if *fixed {
            assert_eq!(
                built.heightmap.h[i].to_bits(),
                bed.map.h[i].to_bits(),
                "a fixed vertex moved"
            );
        } else if built.heightmap.h[i].to_bits() != bed.map.h[i].to_bits() {
            moved += 1;
        }
    }
    assert!(moved > 0, "the ground was not shaped at all");
}

#[test]
fn the_zero_of_the_model_is_the_position() {
    let mut bed = Bed::new();
    // a model whose rectangle lies 3 m east and 2 m south of its zero
    bed.models = vec![off_centre(house_model(
        "off.p3d",
        Category::House,
        10.0,
        8.0,
    ))];
    // the user puts it down a quarter turn clockwise, so that its long side runs north
    bed.house(1, (1000.0, 1000.0), 10.0, 8.0);
    bed.user.by_id.insert(
        BuildingId::Way(1),
        UserSite::Put {
            at: (1000.0, 1000.0),
            yaw: std::f64::consts::FRAC_PI_2,
            model: "off.p3d".to_string(),
        },
    );
    let (_, built) = bed.built();
    let mine = placed(&built, BuildingId::Way(1));
    assert_eq!(mine.len(), 1);
    // the zero of the model stands where the user put it, to the bit
    assert_eq!(
        (mine[0].at.0.to_bits(), mine[0].at.1.to_bits()),
        (1000.0_f64.to_bits(), 1000.0_f64.to_bits()),
        "the place of the building is not the zero of its model: {:?}",
        mine[0].at
    );
    // the middle of the outline is 2 m west and 3 m south of it: the offset turned with the building, not with the map
    let box_of_it = box_of(mine[0]);
    assert!(
        (box_of_it.centre.0 - 998.0).abs() < 1e-6 && (box_of_it.centre.1 - 997.0).abs() < 1e-6,
        "the middle of the outline is not 2 m west and 3 m south of the zero: {:?}",
        box_of_it.centre
    );
    // and the long side runs north now, the short one east
    assert!(
        (box_of_it.half.0 - 4.0).abs() < 1e-6 && (box_of_it.half.1 - 5.0).abs() < 1e-6,
        "the model did not turn a quarter: {:?}",
        box_of_it.half
    );

    // the same on a site that the plan places: its wall runs 10 m north, so the model turns with it
    let mut bed = Bed::new();
    bed.models = vec![off_centre(house_model(
        "off.p3d",
        Category::House,
        10.0,
        8.0,
    ))];
    let mut north = site(1, (500.0, 500.0), 10.0, 8.0, HOUSE);
    north.rect.along = NORTH;
    bed.read.sites.push(north);
    let (_, built) = bed.built();
    let mine = placed(&built, BuildingId::Way(1));
    assert_eq!(mine.len(), 1, "the building was dropped");
    let box_of_it = box_of(mine[0]);
    assert!(
        (box_of_it.centre.0 - 500.0).abs() < 1e-6 && (box_of_it.centre.1 - 500.0).abs() < 1e-6,
        "the middle of the outline is not on the wish: {:?}",
        box_of_it.centre
    );
    assert!(
        (box_of_it.half.0 - 4.0).abs() < 1e-6 && (box_of_it.half.1 - 5.0).abs() < 1e-6,
        "the model did not turn a quarter: {:?}",
        box_of_it.half
    );
    // and the zero of the model is not the place of the building: it stands 3.6 m away
    let away = (mine[0].at.0 - box_of_it.centre.0).hypot(mine[0].at.1 - box_of_it.centre.1);
    assert!(
        away > 1.0,
        "the position is the middle of the rectangle, not the zero: {:?}",
        mine[0].at
    );
}

#[test]
fn the_order_of_the_input_does_not_count() {
    let mut bed = Bed::new();
    // a slope, so that the ground under a building depends on what stands already
    bed.map = terrain(|x, y| 100.0 + 0.05 * x + 0.03 * y);
    bed.fixed = vec![false; bed.map.h.len()];
    bed.house(1, (1000.0, 1000.0), 10.0, 8.0);
    bed.house(2, (1030.0, 1000.0), 12.0, 8.0);
    bed.house(3, (1060.0, 1000.0), 8.0, 6.0);
    bed.house(4, (500.0, 500.0), 10.0, 8.0);
    // two buildings of the user, one on the other, on the same slope
    for (id, at) in [(5, (700.0, 700.0)), (6, (701.0, 700.5))] {
        bed.house(id, at, 10.0, 8.0);
        bed.user.by_id.insert(
            BuildingId::Way(id),
            UserSite::Put {
                at,
                yaw: 0.0,
                model: "house.p3d".to_string(),
            },
        );
    }
    let (_, first) = bed.built();
    // the same buildings, read the other way round
    bed.read.sites.reverse();
    let (_, second) = bed.built();
    assert_eq!(
        first.buildings, second.buildings,
        "the order of the input counts"
    );
    assert_eq!(
        first.dropped, second.dropped,
        "the order of the input counts"
    );
    let heights = |built: &BuildingsBuilt| -> Vec<u32> {
        built.heightmap.h.iter().map(|h| h.to_bits()).collect()
    };
    assert_eq!(
        heights(&first),
        heights(&second),
        "the ground was shaped differently"
    );
}

#[test]
fn a_group_far_away_changes_nothing_here() {
    let mut bed = Bed::new();
    // the group here has the higher ids, so the far one is placed first
    bed.house(4, (500.0, 500.0), 10.0, 8.0);
    bed.house(5, (530.0, 500.0), 12.0, 8.0);
    bed.house(6, (560.0, 500.0), 8.0, 6.0);
    let (_, before) = bed.built();
    // a group 1.5 km away, with the lower ids
    bed.house(1, (1500.0, 1500.0), 10.0, 8.0);
    bed.house(2, (1530.0, 1500.0), 12.0, 8.0);
    let (_, after) = bed.built();
    let here = |built: &BuildingsBuilt| -> Vec<PlacedBuilding> {
        built
            .buildings
            .iter()
            .filter(|building| building.at.0 < 1000.0)
            .cloned()
            .collect()
    };
    assert_eq!(
        here(&before),
        here(&after),
        "a far group moved a building here"
    );
    assert_eq!(here(&after).len(), 3, "a group here is missing");
}

#[test]
fn a_stop_ends_it() {
    let mut bed = Bed::new();
    bed.house(1, (1000.0, 1000.0), 10.0, 8.0);
    bed.house(2, (530.0, 500.0), 12.0, 8.0);
    let plan = bed.plan();
    let stop = Stop::new();
    stop.ask();
    assert_eq!(bed.place(&plan, &stop).err(), Some(Stopped));
    // and one that is never asked does not
    assert!(bed.place(&plan, &Stop::NEVER).is_ok());
}

#[test]
fn a_building_on_a_road_is_a_fault_and_a_hair_beside_it_is_not() {
    let mut bed = Bed::new();
    // a service road: 3 m each side, and 1.5 m more to keep free
    bed.road(1, "service", &[(900.0, 1000.0), (1100.0, 1000.0)]);
    // the user put one in the middle of the road, and one whose wall reaches 0.2 m into what the road keeps free
    bed.house(1, (1000.0, 1000.0), 10.0, 8.0);
    bed.house(2, (1000.0, 1008.3), 10.0, 8.0);
    for (id, at) in [(1, (1000.0, 1000.0)), (2, (1000.0, 1008.3))] {
        bed.user.by_id.insert(
            BuildingId::Way(id),
            UserSite::Put {
                at,
                yaw: 0.0,
                model: "house.p3d".to_string(),
            },
        );
    }
    let (_, built) = bed.built();
    assert_eq!(placed(&built, BuildingId::Way(1)).len(), 1);
    assert_eq!(placed(&built, BuildingId::Way(2)).len(), 1);
    assert_eq!(
        check_built(&built, &bed.around, &bed.models, MAP_M),
        [(BuildingId::Way(1), Fault::On(Obstacle::SmallRoad))],
        "only the one on the road is a fault"
    );
}

#[test]
fn a_users_object_outside_the_catalogue_is_in_the_way() {
    let mut bed = Bed::new();
    // the user put an object of the game in the middle of a house of ours
    bed.house(1, (1000.0, 1000.0), 10.0, 8.0);
    bed.house(2, (1000.0, 1000.0), 10.0, 8.0);
    bed.user.by_id.insert(
        BuildingId::Way(2),
        UserSite::Put {
            at: (1000.0, 1000.0),
            yaw: 0.0,
            model: "dz/something_else.p3d".to_string(),
        },
    );
    let (_, built) = bed.built();
    let object = placed(&built, BuildingId::Way(2));
    assert_eq!(object.len(), 1, "the user's object was dropped");
    let ours = placed(&built, BuildingId::Way(1));
    assert_eq!(ours.len(), 1, "the house of ours was dropped");
    assert!(
        ours[0].moved_m > 1.0,
        "the house stands on the object of the user: moved {} m",
        ours[0].moved_m
    );
    assert!(
        overlap_area(&box_of(ours[0]), &box_of(object[0])) < 0.01,
        "the house and the object overlap"
    );
}

#[test]
fn a_put_model_in_another_spelling_is_the_same_model() {
    let mut bed = Bed::new();
    // the catalogue writes it in lower case with `\`; the edit says it in capitals with `/`
    bed.models = vec![house_model(
        "dz\\structures\\house.p3d",
        Category::House,
        10.0,
        8.0,
    )];
    bed.house(1, (1000.0, 1000.0), 10.0, 8.0);
    bed.user.by_id.insert(
        BuildingId::Way(1),
        UserSite::Put {
            at: (1000.0, 1000.0),
            yaw: 0.0,
            model: "DZ/Structures/House.P3D".to_string(),
        },
    );
    let (plan, built) = bed.built();
    let chosen = plan.chosen[0].as_ref().expect("the building is chosen");
    assert_eq!(
        chosen.built.as_ref().map(Built::path),
        Some("dz\\structures\\house.p3d".to_string()),
        "the model of the catalogue was not found"
    );
    // and it stands as a building of ours, not as an object of the game
    let mine = placed(&built, BuildingId::Way(1));
    assert_eq!(mine.len(), 1);
    assert_eq!(mine[0].model, "dz\\structures\\house.p3d");
    assert_eq!(
        box_of(mine[0]).half.0.to_bits(),
        5.0_f64.to_bits(),
        "it is no 2 m square"
    );
}

#[test]
fn a_landmark_across_the_road_is_placed_and_its_driveway_leads_to_its_place() {
    // a landmark north of a service road whose own side is a lot: its only place is across the road, and the driveway
    // that led to its place on the map is treated as for any building that is spread away from it
    let at = (1100.0, 1010.0);
    let land = |bed: &mut Bed| {
        bed.around.kept.push(kept(
            KeepKind::Lot,
            Outline::Ring {
                outer: vec![
                    (1000.0, 1003.0),
                    (1300.0, 1003.0),
                    (1300.0, 1100.0),
                    (1000.0, 1100.0),
                ],
                holes: Vec::new(),
            },
        ));
    };
    let mut bed = Bed::new();
    bed.road(
        1,
        "service",
        &[(1000.0, 1000.0), (1100.0, 1000.0), (1300.0, 1000.0)],
    );
    // from the road, at their shared node, past the place of the landmark
    bed.driveway(2, &[101, 201], &[(1100.0, 1000.0), (1100.0, 1030.0)]);
    land(&mut bed);
    bed.tagged(
        1,
        at,
        10.0,
        8.0,
        &[("building", "house"), ("historic", "yes")],
    );
    let (plan, built) = bed.built();
    // it stands across the road and is not reported as dropped
    let stands = placed(&built, BuildingId::Way(1));
    assert_eq!(
        stands.len(),
        1,
        "dropped: {:?}",
        why_dropped(&built, BuildingId::Way(1))
    );
    assert_eq!(why_dropped(&built, BuildingId::Way(1)), None);
    assert!(
        stands[0].at.1 < 1000.0,
        "it did not cross: {:?}",
        stands[0].at
    );
    // and the check of the placed buildings finds no fault of the rules
    assert_eq!(
        check_built(&built, &bed.around, &bed.models, MAP_M),
        Vec::new()
    );
    // the driveway is cut where it was, whatever became of the building
    let cut = plan
        .changes
        .driveways
        .get("osm/way/2/0")
        .copied()
        .expect("the driveway stays");
    let Extent::Cut { from_m, to_m } = cut else {
        panic!("the driveway goes: {cut:?}");
    };
    // it is cut from the road to the middle of the building's place on the map, 10 m along
    assert!(
        from_m < 0.01 && (to_m - 10.0).abs() < 0.5,
        "the driveway is cut from {from_m} to {to_m}"
    );
    // the same cut on a map where the landmark keeps its own side, so the driveway reads the place on the map and not
    // where the building stands
    let mut free = Bed::new();
    free.road(
        1,
        "service",
        &[(1000.0, 1000.0), (1100.0, 1000.0), (1300.0, 1000.0)],
    );
    free.driveway(2, &[101, 201], &[(1100.0, 1000.0), (1100.0, 1030.0)]);
    free.tagged(
        1,
        at,
        10.0,
        8.0,
        &[("building", "house"), ("historic", "yes")],
    );
    let (kept_plan, kept_built) = free.built();
    assert!(placed(&kept_built, BuildingId::Way(1))[0].moved_m < 0.01);
    assert_eq!(kept_plan.changes.driveways, plan.changes.driveways);
}

// --- the last resort over all groups (design 6.7, rule 3)

/// A rectangle of `from` to `to`, as a lot.
fn a_lot(from: (f64, f64), to: (f64, f64)) -> naves_core::surround::KeptShape {
    kept(
        KeepKind::Lot,
        Outline::Ring {
            outer: vec![from, (to.0, from.1), to, (from.0, to.1)],
            holes: Vec::new(),
        },
    )
}

/// A small road along y = 1000 with a lot over all of its north side, and a lot over its south side but a pocket 20 m a
/// side around (994, 985) that holds one house of 10 by 8 m and nothing else.
fn a_pocket_south_of_a_small_road(bed: &mut Bed) -> &mut Bed {
    bed.road(9, "residential", &[(800.0, 1000.0), (1200.0, 1000.0)]);
    // north of the road, deeper than the reach of a single building, so that there is no place of one's own there
    bed.around
        .kept
        .push(a_lot((850.0, 1003.5), (1150.0, 1150.0)));
    // south of it, everything but the pocket
    bed.around.kept.push(a_lot((850.0, 900.0), (984.0, 996.5)));
    bed.around
        .kept
        .push(a_lot((1004.0, 900.0), (1150.0, 996.5)));
    bed.around.kept.push(a_lot((984.0, 900.0), (1004.0, 975.0)));
    bed.around.kept.push(a_lot((984.0, 995.0), (1004.0, 996.5)));
    bed
}

#[test]
fn a_house_of_an_early_group_does_not_take_the_place_of_a_later_group() {
    // the group of id 1 has no place on its own side of the road: the nearest one across it is the only place of the
    // house of the group of id 2, which is placed after it
    let mut bed = Bed::new();
    a_pocket_south_of_a_small_road(&mut bed);
    // due north of the later house, 58 m away, so that the pocket is on one of the rings of the early one
    bed.house(1, (994.0, 1043.5), 10.0, 8.0);
    bed.house(2, (994.0, 985.5), 10.0, 8.0);
    let (plan, built) = bed.built();
    assert_eq!(plan.groups.len(), 2, "two groups");
    let later = placed(&built, BuildingId::Way(2));
    assert_eq!(later.len(), 1, "the later house: {:?}", built.dropped);
    assert!(later[0].moved_m < 1e-9, "{:?}", later[0]);
    assert!(
        (later[0].at.0 - 994.0).abs() < 1e-9 && (later[0].at.1 - 985.5).abs() < 1e-9,
        "{:?}",
        later[0]
    );
    // the early house does not stand, and it keeps the reason its own group gave it
    assert!(
        placed(&built, BuildingId::Way(1)).is_empty(),
        "{:?}",
        placed(&built, BuildingId::Way(1))
    );
    assert_eq!(
        why_dropped(&built, BuildingId::Way(1)),
        Some(DropReason::NoRoom)
    );
    // and the house that stands without it is the same, field by field
    let mut alone = Bed::new();
    a_pocket_south_of_a_small_road(&mut alone);
    alone.house(2, (994.0, 985.5), 10.0, 8.0);
    let (_, only) = alone.built();
    assert_eq!(only.buildings.len(), 1, "{:?}", only.dropped);
    assert_eq!(built.buildings, only.buildings);
    // nobody stands twice
    let mut ids: Vec<BuildingId> = built.buildings.iter().map(|b| b.id).collect();
    ids.dedup();
    assert_eq!(ids.len(), built.buildings.len());
}
