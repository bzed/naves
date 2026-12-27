// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Which buildings stand and as what, and what that does to the roads (design 6.4 to 6.6 of the buildings): `plan`.
//!
//! Positions are metres east and north of the south-west corner of the map, at 1:1, where a real metre is a map metre.

#![expect(
    clippy::cast_precision_loss,
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "test code; failing loudly is the point, and the numbers are small"
)]

use std::collections::BTreeMap;

use naves_core::buildings::network::{RoadRule, StreetClass, street_classes};
use naves_core::buildings::{
    BuildingId, BuildingModel, BuildingPlan, Category, DropReason, Entrance, EntranceKind,
    GroupKind, PlanInput, ReadSites, Role, Site, SkippedSites, UserSite, UserSites, plan,
};
use naves_core::features::{Feature, Source, classify, small_streets};
use naves_core::flat::{Point, Rect};
use naves_core::osm::{OsmWay, OsmWays};
use naves_core::project::{BuildingSettings, Scale};
use naves_core::roadnet::{RoadGraph, build_graph, stretch_ways};

const CELL_M: f32 = 4.0;
const EAST: Point = (1.0, 0.0);
const SOUTH: Point = (0.0, -1.0);
const HOUSE: &[(&str, &str)] = &[("building", "yes")];

fn tags_of(tags: &[(&str, &str)]) -> BTreeMap<String, String> {
    tags.iter()
        .map(|&(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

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

/// The building way `n` of `width` by `depth` metres around `at`, in map metres.
fn site(n: i64, at: Point, width: f64, depth: f64, tags: &[(&str, &str)]) -> Site {
    Site {
        id: BuildingId::Way(n),
        rect: Rect {
            centre: at,
            along: EAST,
            half: (width / 2.0, depth / 2.0),
        },
        long_m: width.max(depth),
        area_m2: width * depth,
        tags: tags_of(tags),
        around: None,
        farmyard: None,
        inside: Vec::new(),
    }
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
    scale: Scale,
    settings: BuildingSettings,
}

impl Bed {
    /// Buildings and roads, at 1:1.
    fn new() -> Bed {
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
        let _ = highway;
        self.classes = street_classes(&OsmWays {
            ways: self.ways.clone(),
            skipped: 0,
        });
        self.graph = build_graph(&self.features);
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

    /// The category of each site the plan chose, `None` for the ones it did not.
    fn categories(&self, plan: &BuildingPlan<'_>) -> Vec<Option<Category>> {
        (0..self.read.sites.len())
            .map(|i| plan.chosen[i].as_ref().map(|chosen| chosen.category))
            .collect()
    }
}

// --- plan

#[test]
fn villages_and_towns_are_not_yet_and_keep_their_roads() {
    let mut bed = Bed::new();
    bed.road(1, "service", &[(1020.0, 1000.0), (1300.0, 1000.0)]);
    // nine houses in a row along the road: a village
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
    // none of them is chosen
    for member in &village.members {
        assert!(
            plan.chosen[*member].is_none(),
            "a village building was chosen"
        );
    }
    assert_eq!(
        plan.dropped
            .iter()
            .filter(|(_, why)| *why == DropReason::NotYet)
            .count(),
        9
    );
    // and the road of the village stays, although nothing of it is chosen: its members count as chosen for the rules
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
    // the rest of the town is not chosen yet
    assert!(plan.chosen[2].is_none(), "a town building was chosen");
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
    let plan = bed.plan();
    let chosen = plan.chosen[4].as_ref().expect("the wanted one is chosen");
    assert_eq!(chosen.role, Role::Landmark, "a wish counts like a landmark");
    assert_eq!(
        plan.dropped
            .iter()
            .filter(|(_, why)| *why == DropReason::NotYet)
            .count(),
        8,
        "the rest of the village is still not chosen"
    );
}
