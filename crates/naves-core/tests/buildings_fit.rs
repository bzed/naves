// SPDX-FileCopyrightText: 2027 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Which models a building may get at all: what it is, where it stands and what stands around it (design 2027-01-02,
//! parts 1 and 2).

use std::collections::{BTreeMap, BTreeSet};

use naves_core::buildings::network::street_classes;
use naves_core::buildings::{
    BuildingId, BuildingModel, Built, Category, GroupKind, HouseSet, Landuse, ModelClimate,
    ModelSet, PlaceKind, PlanInput, Purpose, ReadSites, Role, Site, SkippedSites, Standing, Suits,
    SuitsInput, UserSites, category, plan, provisional, purposes, smaller, stand_ins, suits, vary,
};
use naves_core::climate::Climate;
use naves_core::features::{Feature, Source, classify};
use naves_core::heightmap::Heightmap;
use naves_core::osm::{OsmWay, OsmWays};
use naves_core::project::BuildingSettings;
use naves_core::project::Scale;
use naves_core::roadnet::build_graph;

#[path = "common/buildings.rs"]
mod buildings;
use buildings::{model, site, tags_of, terrain};

/// The things a building with these tags is, for a house that the tags are on.
fn named(tags: &[(&str, &str)]) -> Vec<Purpose> {
    purposes(&site(1, (0.0, 0.0), 10.0, 8.0, tags))
        .into_iter()
        .collect()
}

#[test]
fn the_tags_name_what_a_building_is() {
    for (key, value, expected) in [
        ("amenity", "fuel", Purpose::Fuel),
        ("amenity", "fire_station", Purpose::Fire),
        ("building", "fire_station", Purpose::Fire),
        ("amenity", "police", Purpose::Police),
        ("amenity", "clinic", Purpose::Hospital),
        ("building", "hospital", Purpose::Hospital),
        ("landuse", "quarry", Purpose::Quarry),
        ("man_made", "mineshaft", Purpose::Mine),
        ("industrial", "mine", Purpose::Mine),
        ("product", "gravel;cement", Purpose::Cement),
        ("product", "coal", Purpose::Coal),
        ("power", "plant", Purpose::Power),
        ("power", "substation", Purpose::Power),
        ("railway", "station", Purpose::Station),
        ("historic", "railway_station", Purpose::Station),
        ("disused:railway", "station", Purpose::Station),
        ("amenity", "studio", Purpose::Radio),
        ("communication:radio", "yes", Purpose::Radio),
    ] {
        assert_eq!(named(&[(key, value)]), [expected], "{key}={value}");
    }
}

#[test]
fn a_house_with_panels_and_an_ordinary_works_are_no_power_station() {
    for tags in [
        &[("building", "house")][..],
        &[("power", "generator"), ("generator:source", "solar")],
        &[("power", "plant"), ("plant:source", "solar")],
        &[
            ("power", "plant"),
            ("plant:source", "solar"),
            ("industrial", "power_plant"),
        ],
        &[("landuse", "industrial")],
        &[("man_made", "works")],
        &[("communication:radio", "no")],
        &[("office", "government")],
    ] {
        assert_eq!(named(tags), [], "{tags:?}");
    }
}

#[test]
fn what_is_inside_and_around_a_building_names_it_too() {
    let mut one = site(1, (0.0, 0.0), 10.0, 8.0, &[("building", "yes")]);
    one.inside = vec![tags_of(&[("amenity", "police")])];
    one.setting.purposes = vec![Purpose::Quarry];
    let found: Vec<Purpose> = purposes(&one).into_iter().collect();
    assert_eq!(found, [Purpose::Police, Purpose::Quarry]);
}

// --- what a building is (part 1, points 3, 4 and 8)

/// What a main building with these tags is, alone, in real square metres.
fn is(tags: &[(&str, &str)], area_m2: f64) -> Category {
    let one = Site {
        area_m2,
        ..site(1, (0.0, 0.0), 10.0, 8.0, tags)
    };
    category(&one, GroupKind::Single, Role::Main, false, false)
}

#[test]
fn the_one_special_thing_a_tag_names_wins_over_shape_and_side_use() {
    use Category as C;
    let table: &[(&[(&str, &str)], C)] = &[
        (
            &[
                ("building", "yes"),
                ("tourism", "alpine_hut"),
                ("amenity", "restaurant"),
            ],
            C::Hut,
        ),
        (
            &[("building", "detached"), ("tourism", "alpine_hut")],
            C::Hut,
        ),
        (
            &[
                ("building", "house"),
                ("tourism", "wilderness_hut"),
                ("shop", "gift"),
            ],
            C::Hut,
        ),
        (&[("building", "hotel"), ("tourism", "alpine_hut")], C::Hut),
        (&[("building", "house"), ("railway", "station")], C::Station),
        (
            &[("building", "detached"), ("historic", "railway_station")],
            C::Station,
        ),
        (
            &[
                ("building", "yes"),
                ("historic", "railway_station"),
                ("amenity", "cafe"),
            ],
            C::Station,
        ),
        (
            &[("building", "house"), ("amenity", "place_of_worship")],
            C::Church,
        ),
        (
            &[("building", "detached"), ("amenity", "place_of_worship")],
            C::Church,
        ),
        // a building that names another thing stays what it is
        (
            &[("building", "school"), ("amenity", "place_of_worship")],
            C::School,
        ),
        (
            &[("building", "barn"), ("tourism", "wilderness_hut")],
            C::Barn,
        ),
        // a guest house is none of them
        (&[("building", "yes"), ("tourism", "guest_house")], C::House),
    ];
    for (tags, expected) in table {
        assert_eq!(is(tags, 200.0), *expected, "{tags:?}");
    }
}

#[test]
fn a_hikers_hut_inside_a_building_makes_it_one() {
    let mut one = site(1, (0.0, 0.0), 20.0, 10.0, &[("building", "yes")]);
    one.inside = vec![
        tags_of(&[("amenity", "restaurant")]),
        tags_of(&[("tourism", "alpine_hut")]),
    ];
    let found = category(&one, GroupKind::Single, Role::Main, false, false);
    assert_eq!(found, Category::Hut);
}

#[test]
fn a_home_for_the_old_is_a_large_house_and_no_school() {
    for tags in [
        &[("building", "nursing_home")][..],
        &[("building", "yes"), ("amenity", "nursing_home")],
        &[("building", "yes"), ("amenity", "social_facility")],
        &[("building", "yes"), ("amenity", "childcare")],
    ] {
        assert_eq!(is(tags, 900.0), Category::Apartment, "{tags:?}");
        assert_eq!(is(tags, 150.0), Category::House, "{tags:?}");
    }
}

#[test]
fn a_large_lone_building_is_a_barn_only_by_the_fields() {
    let mut one = site(1, (0.0, 0.0), 30.0, 15.0, &[("building", "yes")]);
    let of = |one: &Site| category(one, GroupKind::Single, Role::Main, false, false);
    assert_eq!(of(&one), Category::Apartment);
    one.setting.farmed = true;
    assert_eq!(of(&one), Category::Barn);
    // a house is a house there too
    one.area_m2 = 200.0;
    assert_eq!(of(&one), Category::House);
}

#[test]
fn a_building_of_a_works_or_a_petrol_station_is_no_house() {
    let mut one = site(1, (0.0, 0.0), 20.0, 15.0, &[("building", "yes")]);
    let of = |one: &Site| category(one, GroupKind::Village, Role::Main, false, false);
    one.setting.purposes = vec![Purpose::Quarry];
    assert_eq!(of(&one), Category::Industrial);
    one.area_m2 = 30.0;
    assert_eq!(of(&one), Category::Shed);
    one.setting.purposes = vec![Purpose::Fuel];
    assert_eq!(of(&one), Category::Shop);
}

// --- where a building is, and what suits it there (part 1, points 1, 2, 5 and 6)

const HUT: &[(&str, &str)] = &[("building", "hut")];
const ALPINE: &[(&str, &str)] = &[("building", "yes"), ("tourism", "alpine_hut")];

fn main_in(group: GroupKind) -> Standing {
    Standing {
        group,
        role: Role::Main,
    }
}

/// What suits each of `sites`, all in groups of this kind, on a map of 1:2.
fn suiting(sites: &[Site], group: GroupKind, ground: Option<&Heightmap>) -> Vec<Suits> {
    let scale = Scale {
        horizontal: 0.5,
        height: 1.0,
    };
    suits(&SuitsInput {
        sites,
        standing: &vec![main_in(group); sites.len()],
        scale: &scale,
        terrain: ground,
    })
}

fn places(suits: &Suits) -> Vec<PlaceKind> {
    suits.places.iter().copied().collect()
}

#[test]
fn a_building_is_in_the_forest_only_where_it_is_alone() {
    let mut sites = vec![site(1, (0.0, 0.0), 8.0, 6.0, HUT)];
    sites[0].setting.forest = true;
    let of = |sites: &[Site], group| places(&suiting(sites, group, None)[0]);
    assert_eq!(of(&sites, GroupKind::Single), [PlaceKind::Forest]);
    assert_eq!(
        of(&sites, GroupKind::Farm),
        [PlaceKind::Farm, PlaceKind::Forest]
    );
    assert_eq!(of(&sites, GroupKind::Village), [PlaceKind::Village]);
    // three others within 130 m leave it alone, a fourth does not, and one 140 m away does not count
    for (n, x) in [(2, 20.0), (3, 40.0), (4, 99.0), (5, 140.0)] {
        sites.push(site(n, (x, 0.0), 8.0, 6.0, HUT));
    }
    assert_eq!(of(&sites, GroupKind::Single), [PlaceKind::Forest]);
    sites.push(site(6, (0.0, 60.0), 8.0, 6.0, HUT));
    assert_eq!(of(&sites, GroupKind::Single), []);
}

#[test]
fn the_mountains_are_where_the_ground_rises() {
    let sites = [site(1, (512.0, 512.0), 8.0, 6.0, HUT)];
    let of = |ground: &Heightmap, group| places(&suiting(&sites, group, Some(ground))[0]);
    // 1:2 with heights as they are: 250 m each way are 500 m in reality
    let steep = terrain(1024.0, 16.0, |x, _| 0.5 * x);
    let hilly = terrain(1024.0, 16.0, |x, _| 0.2 * x);
    assert_eq!(of(&steep, GroupKind::Single), [PlaceKind::Mountain]);
    assert_eq!(of(&hilly, GroupKind::Single), []);
    assert_eq!(of(&steep, GroupKind::Village), [PlaceKind::Village]);
}

#[test]
fn a_hikers_hut_alone_is_in_the_mountains_whatever_the_ground() {
    let sites = [site(1, (0.0, 0.0), 8.0, 6.0, ALPINE)];
    let found = suiting(&sites, GroupKind::Single, None);
    assert_eq!(places(&found[0]), [PlaceKind::Mountain]);
    let found = suiting(&sites, GroupKind::Village, None);
    assert_eq!(places(&found[0]), [PlaceKind::Village]);
}

#[test]
fn camp_sites_and_works_are_places_of_their_own() {
    let mut one = site(1, (0.0, 0.0), 8.0, 6.0, HUT);
    one.setting.camp = true;
    let found = suiting(&[one.clone()], GroupKind::Village, None);
    assert_eq!(places(&found[0]), [PlaceKind::Village, PlaceKind::Camp]);
    one.setting.camp = false;
    one.around = Some(Landuse::Industrial);
    let found = suiting(&[one.clone()], GroupKind::Village, None);
    assert_eq!(places(&found[0]), [PlaceKind::Village, PlaceKind::Industry]);
    one.around = None;
    one.setting.purposes = vec![Purpose::Mine];
    let found = suiting(&[one], GroupKind::Single, None);
    assert_eq!(places(&found[0]), [PlaceKind::Industry]);
    assert_eq!(found[0].purposes, BTreeSet::from([Purpose::Mine]));
}

/// The model `site` gets as a building of `category`.
fn gets<'a>(
    models: &'a [BuildingModel],
    site: &Site,
    category: Category,
    at: Standing,
    suits: &Suits,
) -> Option<&'a str> {
    let set = ModelSet::new(models);
    provisional(site, category, at, suits, &set, 0).map(|m| m.path.as_str())
}

fn of_purpose(
    path: &str,
    category: Category,
    sides: (f64, f64),
    purpose: Purpose,
) -> BuildingModel {
    BuildingModel {
        purpose: Some(purpose),
        ..model(path, category, sides.0, sides.1)
    }
}

fn of_set(path: &str, category: Category, sides: (f64, f64), set: HouseSet) -> BuildingModel {
    BuildingModel {
        set: Some(set),
        ..model(path, category, sides.0, sides.1)
    }
}

fn camp_house(path: &str, sides: (f64, f64)) -> BuildingModel {
    BuildingModel {
        places: vec![PlaceKind::Forest, PlaceKind::Mountain, PlaceKind::Camp],
        ..model(path, Category::Hut, sides.0, sides.1)
    }
}

fn in_places(places: &[PlaceKind]) -> Suits {
    Suits {
        places: places.iter().copied().collect(),
        ..Suits::default()
    }
}

#[test]
fn a_model_made_for_one_thing_stands_for_nothing_else() {
    let models = [
        of_purpose("radio", Category::Office, (20.0, 12.0), Purpose::Radio),
        of_purpose("mine", Category::Industrial, (20.0, 12.0), Purpose::Mine),
        model("hall", Category::Warehouse, 30.0, 20.0),
        model("office", Category::Office, 12.0, 10.0),
    ];
    let one = site(1, (0.0, 0.0), 20.0, 12.0, &[("building", "yes")]);
    let at = main_in(GroupKind::Town);
    let plain = Suits::default();
    // the size is right, but the thing is not: the office that is too small, and the hall of the neighbour category
    assert_eq!(
        gets(&models, &one, Category::Office, at, &plain),
        Some("office")
    );
    assert_eq!(
        gets(&models, &one, Category::Industrial, at, &plain),
        Some("hall")
    );
    let named = |purpose| Suits {
        purposes: BTreeSet::from([purpose]),
        ..Suits::default()
    };
    let radio = named(Purpose::Radio);
    assert_eq!(
        gets(&models, &one, Category::Office, at, &radio),
        Some("radio")
    );
    let mine = named(Purpose::Mine);
    assert_eq!(
        gets(&models, &one, Category::Industrial, at, &mine),
        Some("mine")
    );
}

#[test]
fn a_landmark_takes_the_model_made_for_it() {
    let models = [
        of_purpose("police", Category::Police, (12.0, 10.0), Purpose::Police),
        model("barracks", Category::Police, 30.0, 12.0),
    ];
    let one = site(1, (0.0, 0.0), 30.0, 12.0, &[("amenity", "police")]);
    let landmark = Standing {
        group: GroupKind::Town,
        role: Role::Landmark,
    };
    let is_police = Suits {
        purposes: BTreeSet::from([Purpose::Police]),
        ..Suits::default()
    };
    assert_eq!(
        gets(&models, &one, Category::Police, landmark, &is_police),
        Some("police")
    );
}

#[test]
fn a_hut_in_a_village_is_no_camp_house() {
    let models = [
        camp_house("camp", (8.0, 6.0)),
        model("shed", Category::Shed, 6.0, 5.0),
        of_set("wooden", Category::House, (11.0, 9.0), HouseSet::Timber),
        of_set("brick", Category::House, (8.0, 6.0), HouseSet::Masonry),
    ];
    let of = |sides: (f64, f64), group, places: &[PlaceKind]| {
        let one = site(1, (0.0, 0.0), sides.0, sides.1, HUT);
        gets(
            &models,
            &one,
            Category::Hut,
            main_in(group),
            &in_places(places),
        )
    };
    let village = &[PlaceKind::Village];
    assert_eq!(of((8.0, 6.0), GroupKind::Village, village), Some("shed"));
    assert_eq!(of((12.0, 9.0), GroupKind::Village, village), Some("wooden"));
    let forest = &[PlaceKind::Forest];
    assert_eq!(of((8.0, 6.0), GroupKind::Single, forest), Some("camp"));
}

#[test]
fn a_hikers_hut_is_a_camp_house_or_a_large_wooden_house() {
    let models = [
        camp_house("camp", (10.0, 8.0)),
        model("shed", Category::Shed, 9.0, 8.0),
        of_set("wooden", Category::House, (14.0, 11.0), HouseSet::Timber),
        of_set(
            "large_wooden",
            Category::Apartment,
            (19.0, 14.0),
            HouseSet::Timber,
        ),
        of_set("town", Category::Apartment, (20.0, 15.0), HouseSet::TownA),
        of_purpose("fuel", Category::Shop, (20.0, 15.0), Purpose::Fuel),
        model("store", Category::Shop, 20.0, 15.0),
    ];
    let of = |sides: (f64, f64), group, places: &[PlaceKind]| {
        let one = site(1, (0.0, 0.0), sides.0, sides.1, ALPINE);
        gets(
            &models,
            &one,
            Category::Hut,
            main_in(group),
            &in_places(places),
        )
    };
    let mountain = &[PlaceKind::Mountain];
    assert_eq!(of((11.0, 9.0), GroupKind::Single, mountain), Some("camp"));
    assert_eq!(
        of((20.0, 15.0), GroupKind::Single, mountain),
        Some("large_wooden")
    );
    // in a village it is a wooden house, never a shed
    let village = &[PlaceKind::Village];
    assert_eq!(of((9.0, 8.0), GroupKind::Village, village), Some("wooden"));
}

#[test]
fn a_station_is_the_big_or_the_small_one_by_its_size() {
    let models = [
        of_purpose("big", Category::Station, (40.0, 15.0), Purpose::Station),
        of_purpose("small", Category::Station, (16.0, 9.0), Purpose::Station),
        model("house", Category::House, 25.0, 10.0),
    ];
    let of = |sides: (f64, f64), role| {
        let one = site(1, (0.0, 0.0), sides.0, sides.1, &[("railway", "station")]);
        let at = Standing {
            group: GroupKind::Village,
            role,
        };
        let suits = &suiting(std::slice::from_ref(&one), GroupKind::Village, None)[0];
        gets(&models, &one, Category::Station, at, suits)
    };
    for role in [Role::Main, Role::Landmark] {
        assert_eq!(of((45.0, 16.0), role), Some("big"));
        assert_eq!(of((18.0, 10.0), role), Some("small"));
    }
}

#[test]
fn a_large_house_is_a_large_house_or_a_small_block_by_its_size() {
    let models = [
        model("cottage", Category::House, 9.0, 7.0),
        model("large_house", Category::House, 20.0, 15.0),
        model("flats", Category::Apartment, 50.0, 14.0),
    ];
    let of = |width, depth| {
        let one = site(1, (0.0, 0.0), width, depth, &[("building", "nursing_home")]);
        let at = main_in(GroupKind::Village);
        gets(&models, &one, Category::Apartment, at, &Suits::default())
    };
    assert_eq!(of(22.0, 15.0), Some("large_house"));
    assert_eq!(of(45.0, 14.0), Some("flats"));
}

#[test]
fn what_stands_in_for_a_model_suits_the_building_too() {
    let mut first = model("first", Category::Shop, 20.0, 15.0);
    let models = [
        first.clone(),
        of_purpose("fuel", Category::Shop, (17.0, 13.0), Purpose::Fuel),
        BuildingModel {
            places: vec![PlaceKind::Camp],
            ..model("kiosk", Category::Shop, 15.0, 11.0)
        },
        model("store", Category::Shop, 13.0, 9.0),
    ];
    let set = ModelSet::new(&models);
    let wall = site(1, (0.0, 0.0), 20.0, 15.0, &[]).rect;
    let paths = |first: &BuildingModel| -> Vec<&str> {
        (stand_ins(first, &wall, false, None, &set).iter())
            .map(|m| m.path.as_str())
            .collect()
    };
    assert_eq!(paths(&first), ["store"]);
    assert_eq!(
        smaller(&first, &set).map(|m| m.path.as_str()),
        Some("store")
    );
    // for a petrol station the other one stands in as well, before the store
    first.purpose = Some(Purpose::Fuel);
    assert_eq!(paths(&first), ["fuel", "store"]);
}

#[test]
fn variety_brings_no_model_that_does_not_suit() {
    let models = [
        model("a", Category::House, 10.0, 8.0),
        of_purpose("police", Category::House, (10.0, 8.0), Purpose::Police),
    ];
    let set = ModelSet::new(&models);
    let sites = [
        site(1, (0.0, 0.0), 10.0, 8.0, HUT),
        site(2, (20.0, 0.0), 10.0, 8.0, HUT),
    ];
    let chosen = [(0, &models[0]), (1, &models[0])];
    let of = |suits: &[Suits]| -> Vec<&str> {
        let standing = [main_in(GroupKind::Village); 2];
        vary(
            &chosen,
            &sites,
            &standing,
            suits,
            &set,
            0,
            &mut |_, _, _| true,
        )
        .iter()
        .map(|m| m.path.as_str())
        .collect()
    };
    assert_eq!(of(&[Suits::default(), Suits::default()]), ["a", "a"]);
    let police = Suits {
        purposes: BTreeSet::from([Purpose::Police]),
        ..Suits::default()
    };
    assert_eq!(of(&[Suits::default(), police]), ["a", "police"]);
}

// --- how high it may be (part 1, point 7)

fn with_levels(n: i64, at: (f64, f64), levels: &str) -> Site {
    let tags = [("building", "house"), ("building:levels", levels)];
    site(n, at, 10.0, 8.0, &tags)
}

#[test]
fn a_building_has_at_most_one_storey_more_than_its_tag_says() {
    for (levels, most) in [("1", 2), ("2", 3), ("2.5", 4), ("7", 8)] {
        let sites = [with_levels(1, (0.0, 0.0), levels)];
        let found = suiting(&sites, GroupKind::Village, None);
        assert_eq!(found[0].storeys, Some(most), "{levels}");
    }
}

#[test]
fn without_a_tag_the_storeys_are_those_around_it_or_of_its_place() {
    // the map is 1:2, so 200 m in reality are 100 m
    let mut sites = vec![site(1, (0.0, 0.0), 10.0, 8.0, HUT)];
    let of = |sites: &[Site], group| suiting(sites, group, None)[0].storeys;
    for (group, most) in [
        (GroupKind::Town, 3),
        (GroupKind::Village, 2),
        (GroupKind::Farm, 2),
        (GroupKind::Single, 2),
    ] {
        assert_eq!(of(&sites, group), Some(most), "{group:?}");
    }
    sites.push(with_levels(2, (30.0, 0.0), "4"));
    sites.push(with_levels(3, (60.0, 0.0), "1"));
    sites.push(with_levels(4, (110.0, 0.0), "5"));
    assert_eq!(
        of(&sites, GroupKind::Village),
        Some(2),
        "two near ones are too few"
    );
    sites.push(with_levels(5, (0.0, 90.0), "5"));
    assert_eq!(
        of(&sites, GroupKind::Village),
        Some(4),
        "the median of 1, 4 and 5"
    );
}

#[test]
fn the_model_keeps_to_the_storeys_as_long_as_one_does() {
    let high = |path, sides: (f64, f64), storeys| BuildingModel {
        storeys,
        ..model(path, Category::House, sides.0, sides.1)
    };
    let models = [
        high("four", (12.0, 10.0), 4),
        high("three", (10.0, 9.0), 3),
        high("two", (8.5, 7.0), 2),
    ];
    let one = site(1, (0.0, 0.0), 12.0, 10.0, &[("building", "house")]);
    let of = |storeys, models: &[BuildingModel]| {
        let suits = Suits {
            storeys,
            ..Suits::default()
        };
        let at = main_in(GroupKind::Village);
        gets(models, &one, Category::House, at, &suits).map(str::to_string)
    };
    assert_eq!(of(None, &models).as_deref(), Some("four"));
    assert_eq!(of(Some(3), &models).as_deref(), Some("three"));
    assert_eq!(of(Some(2), &models).as_deref(), Some("two"));
    // none is low enough: the lowest there is, whatever its size
    assert_eq!(of(Some(1), &models).as_deref(), Some("two"));
    assert_eq!(of(Some(1), &models[..2]).as_deref(), Some("three"));
}

#[test]
fn halls_keep_to_the_height_of_their_place_and_churches_to_none() {
    let high = |path, category, height| {
        let mut one = model(path, category, 20.0, 15.0);
        one.shape.height = height;
        one
    };
    let models = [
        high("tall_hall", Category::Industrial, 15.0),
        high("hall", Category::Industrial, 11.0),
        high("low_hall", Category::Industrial, 8.0),
        BuildingModel {
            storeys: 6,
            ..high("church", Category::Church, 40.0)
        },
    ];
    let plain = site(1, (0.0, 0.0), 20.0, 15.0, &[("building", "industrial")]);
    let of = |category, site: &Site, group| {
        let suits = &suiting(std::slice::from_ref(site), group, None)[0];
        gets(&models, site, category, main_in(group), suits)
    };
    let hall = Category::Industrial;
    assert_eq!(of(hall, &plain, GroupKind::Village), Some("low_hall"));
    let in_town = suiting(std::slice::from_ref(&plain), GroupKind::Town, None);
    assert!(!in_town[0].low_enough(&models[0]));
    assert!(in_town[0].low_enough(&models[1]));
    let tagged = with_levels(1, (0.0, 0.0), "3");
    let in_village = suiting(std::slice::from_ref(&tagged), GroupKind::Village, None);
    assert!(
        in_village[0].low_enough(&models[0]),
        "three storeys are as high"
    );
    // on a farm and alone its own tag holds too, and without one it is as high as it is
    let one_storey = with_levels(1, (0.0, 0.0), "1");
    for group in [GroupKind::Farm, GroupKind::Single] {
        assert_eq!(of(hall, &one_storey, group), Some("low_hall"));
        let untagged = suiting(std::slice::from_ref(&plain), group, None);
        assert!(untagged[0].low_enough(&models[0]));
    }
    assert_eq!(
        of(Category::Church, &plain, GroupKind::Village),
        Some("church")
    );
}

#[test]
fn a_school_and_a_clinic_keep_their_own_model_whatever_its_storeys() {
    // one can tell a school from a block of offices or flats only by its model: it stays one where it has the size of the building
    for (tag, own) in [("school", Category::School), ("clinic", Category::Hospital)] {
        let models = [
            BuildingModel {
                storeys: 4,
                ..model("own", own, 48.0, 26.0)
            },
            model("house", Category::House, 20.0, 14.0),
        ];
        let set = ModelSet::new(&models);
        let standing = Standing {
            group: GroupKind::Single,
            role: Role::Landmark,
        };
        let of = |length: f64, width: f64| {
            let site = site(1, (0.0, 0.0), length, width, &[("building", tag)]);
            let suits = suiting(std::slice::from_ref(&site), GroupKind::Single, None).remove(0);
            provisional(&site, own, standing, &suits, &set, 1).map(|m| m.path.clone())
        };
        assert_eq!(of(50.0, 27.0).as_deref(), Some("own"), "{tag}");
        assert_eq!(
            of(20.0, 14.0).as_deref(),
            Some("house"),
            "{tag}: too large for it"
        );
    }
}

#[test]
fn what_stands_in_or_varies_is_not_higher() {
    let first = BuildingModel {
        storeys: 2,
        ..model("first", Category::House, 20.0, 15.0)
    };
    let models = [
        first.clone(),
        BuildingModel {
            storeys: 5,
            ..model("block", Category::House, 16.0, 12.0)
        },
        BuildingModel {
            storeys: 5,
            ..model("tower", Category::House, 20.0, 15.0)
        },
        model("small", Category::House, 13.0, 9.0),
    ];
    let set = ModelSet::new(&models);
    let wall = site(1, (0.0, 0.0), 20.0, 15.0, &[]).rect;
    let found: Vec<&str> = (stand_ins(&first, &wall, false, None, &set).iter())
        .map(|m| m.path.as_str())
        .collect();
    assert_eq!(found, ["small"]);
    let sites = [
        site(1, (0.0, 0.0), 20.0, 15.0, HUT),
        site(2, (20.0, 0.0), 20.0, 15.0, HUT),
    ];
    let suits = suiting(&sites, GroupKind::Village, None);
    let varied = vary(
        &[(0, &models[0]), (1, &models[0])],
        &sites,
        &[main_in(GroupKind::Village); 2],
        &suits,
        &set,
        0,
        &mut |_, _, _| true,
    );
    assert_eq!(varied[1].path, "first");
}

// --- what the ground takes (part 1, point 9)

#[test]
fn the_ground_falls_under_a_model_as_it_lies() {
    // the ground rises 1 m in 5 to the east and not at all to the north
    let ground = terrain(1024.0, 4.0, |x, _| 0.2 * x);
    let lying = site(1, (512.0, 512.0), 20.0, 10.0, HUT);
    let across = Site {
        rect: naves_core::flat::Rect {
            along: (0.0, 1.0),
            ..lying.rect
        },
        ..lying.clone()
    };
    let mut house = model("house", Category::House, 20.0, 10.0);
    let fall = |site: &Site, model: &BuildingModel| {
        suiting(
            std::slice::from_ref(site),
            GroupKind::Village,
            Some(&ground),
        )[0]
        .fall_m(model)
    };
    // 4 m along the long side and 2 m across it, less the metre a floor takes up
    assert!((fall(&lying, &house) - 3.0).abs() < 1e-3);
    assert!((fall(&across, &house) - 1.0).abs() < 1e-3);
    house.shape.depth = 3.5;
    assert!((fall(&lying, &house) - 0.5).abs() < 1e-3);
    assert!(fall(&across, &house).abs() < 1e-9);
}

#[test]
fn on_a_slope_a_smaller_house_wins_and_on_flat_ground_the_one_that_fits() {
    let models = [
        model("large", Category::House, 22.0, 15.0),
        model("middle", Category::House, 14.0, 10.0),
        model("tiny", Category::House, 8.0, 6.0),
    ];
    let one = site(1, (512.0, 512.0), 22.0, 15.0, &[("building", "house")]);
    let of = |slope: f64, category| {
        let ground = terrain(1024.0, 4.0, |x, _| slope * x);
        let suits = &suiting(
            std::slice::from_ref(&one),
            GroupKind::Village,
            Some(&ground),
        )[0];
        gets(&models, &one, category, main_in(GroupKind::Village), suits).map(str::to_string)
    };
    for category in [Category::House, Category::Apartment] {
        assert_eq!(of(0.0, category).as_deref(), Some("large"));
        assert_eq!(
            of(0.04, category).as_deref(),
            Some("large"),
            "a gentle slope is none"
        );
        // never one of less than half the sides
        assert_eq!(of(0.35, category).as_deref(), Some("middle"));
    }
}

// --- the climate (part 1, point 10)

#[test]
fn a_map_has_no_model_of_another_climate() {
    let of_climate = |path, climate| BuildingModel {
        climate,
        ..model(path, Category::House, 12.0, 10.0)
    };
    let models = [
        of_climate("dry", Some(ModelClimate::Dry)),
        of_climate("temperate", Some(ModelClimate::Temperate)),
        of_climate("any", None),
    ];
    let one = site(1, (0.0, 0.0), 12.0, 10.0, &[("building", "house")]);
    let of = |climate| -> BTreeSet<String> {
        let set = ModelSet::for_climate(&models, climate);
        (0..40)
            .filter_map(|seed| {
                let at = main_in(GroupKind::Village);
                provisional(&one, Category::House, at, &Suits::default(), &set, seed)
            })
            .map(|m| m.path.clone())
            .collect()
    };
    let paths = |of: [&str; 2]| of.map(str::to_string).into_iter().collect::<BTreeSet<_>>();
    assert_eq!(of(Climate::Dry), paths(["any", "dry"]));
    assert_eq!(of(Climate::Temperate), paths(["any", "temperate"]));
    assert_eq!(of(Climate::Cold), paths(["any", "temperate"]));
}

// --- the houses of a place fit together (part 2)

const A_HOUSE: &[(&str, &str)] = &[("building", "house")];

/// Houses of four sets, each in three sizes, two of every size but the large ones of brick.
fn houses_of_all_sets() -> Vec<BuildingModel> {
    let mut found = Vec::new();
    for set in [
        HouseSet::Timber,
        HouseSet::Painted,
        HouseSet::RedRoof,
        HouseSet::Masonry,
    ] {
        for (size, sides) in [
            ("small", (10.0, 8.0)),
            ("middle", (13.0, 10.0)),
            ("large", (17.0, 13.0)),
        ] {
            for n in 1..=2 {
                let path = format!("{}_{size}_{n}", set.id());
                found.push(of_set(&path, Category::House, sides, set));
            }
        }
    }
    found
}

/// A map at 1:1 with some places, and what [`plan`] needs of it.
struct Land {
    read: ReadSites,
    ways: Vec<OsmWay>,
    models: Vec<BuildingModel>,
    climate: Climate,
    ground: Option<Heightmap>,
}

impl Land {
    fn new() -> Land {
        Land {
            read: ReadSites {
                sites: Vec::new(),
                skipped: SkippedSites::default(),
            },
            ways: Vec::new(),
            models: houses_of_all_sets(),
            climate: Climate::Temperate,
            ground: None,
        }
    }

    /// `columns` by `rows` houses from `first` on, 30 m apart, the first at `at`: every third small, middle and large.
    fn place(&mut self, first: i64, at: (f64, f64), columns: u32, rows: u32) -> &mut Land {
        for n in 0..columns * rows {
            let (x, y) = (f64::from(n % columns), f64::from(n / columns));
            let (width, depth) = match n % 3 {
                0 => (10.0, 8.0),
                1 => (13.0, 10.0),
                _ => (17.0, 13.0),
            };
            let here = (at.0 + 30.0 * x, at.1 + 30.0 * y);
            let id = first + i64::from(n);
            self.read.sites.push(site(id, here, width, depth, A_HOUSE));
        }
        self
    }

    /// The set and the model of every house with an id from `ids`, with this seed.
    fn stands(&self, seed: u64, ids: std::ops::Range<i64>) -> Vec<(HouseSet, String)> {
        let scale = Scale {
            horizontal: 1.0,
            height: 1.0,
        };
        let features: Vec<Feature> = (self.ways.iter())
            .filter_map(|way| {
                let kind = classify(&way.tags)?;
                Some(Feature {
                    id: format!("osm/way/{}/0", way.id),
                    way_id: way.id,
                    source: Source::Osm,
                    kind,
                    points: way.points.clone(),
                    nodes: way.nodes.clone(),
                })
            })
            .collect();
        let classes = street_classes(&OsmWays {
            ways: self.ways.clone(),
            skipped: 0,
        });
        let settings = BuildingSettings {
            enabled: true,
            density: 1.0,
            seed,
        };
        let (graph, user) = (build_graph(&features), UserSites::default());
        let made = plan(&PlanInput {
            sites: &self.read,
            graph: &graph,
            classes: &classes,
            features: &features,
            lots: &[],
            models: &self.models,
            user: &user,
            settings: &settings,
            scale: &scale,
            cell_m: 4.0,
            terrain: self.ground.as_ref(),
            climate: self.climate,
        });
        (self.read.sites.iter().zip(&made.chosen))
            .filter(|(site, _)| matches!(site.id, BuildingId::Way(n) if ids.contains(&n)))
            .filter_map(|(_, chosen)| match &chosen.as_ref()?.built {
                Some(Built::Model(model)) => Some((model.set?, model.path.clone())),
                _ => None,
            })
            .collect()
    }

    /// The set most of these houses are of, and how many are of it: none of the last set where none stands.
    fn main_set(&self, seed: u64, ids: std::ops::Range<i64>) -> (HouseSet, usize) {
        let mut count: BTreeMap<HouseSet, usize> = BTreeMap::new();
        for (set, _) in self.stands(seed, ids) {
            *count.entry(set).or_default() += 1;
        }
        (count.into_iter().max_by_key(|(_, n)| *n)).unwrap_or((HouseSet::TownD, 0))
    }

    fn tag(&mut self, every: usize, key: &str, value: &str) -> &mut Land {
        for site in self.read.sites.iter_mut().step_by(every) {
            site.tags.insert(key.to_string(), value.to_string());
        }
        self
    }
}

#[test]
fn the_houses_of_a_village_are_of_one_set_and_a_guest() {
    let mut land = Land::new();
    land.place(1, (1000.0, 1000.0), 8, 5);
    let mut mains = BTreeSet::new();
    for seed in 0..12 {
        let stands = land.stands(seed, 1..41);
        assert_eq!(stands.len(), 40);
        let (main, _) = land.main_set(seed, 1..41);
        mains.insert(main);
        let guests = stands
            .iter()
            .filter(|(set, _)| *set == HouseSet::Masonry)
            .count();
        assert!(guests <= 10 && guests > 0, "at most a quarter: {guests}");
        assert!(
            stands
                .iter()
                .all(|(set, _)| [main, HouseSet::Masonry].contains(set)),
            "{stands:?}"
        );
        // no village of one house: every size of the set and both of each
        let models: BTreeSet<&String> = stands.iter().map(|(_, path)| path).collect();
        assert!(models.len() >= 6, "{models:?}");
        assert_eq!(
            land.stands(seed, 1..41),
            stands,
            "the same seed, the same houses"
        );
    }
    assert!(mains.len() >= 2, "the seed draws the set: {mains:?}");
    assert!(!mains.contains(&HouseSet::Masonry), "{mains:?}");
}

#[test]
fn the_tags_of_a_fifth_of_the_houses_say_the_set() {
    for (key, value, set) in [
        ("building:material", "wood", HouseSet::Timber),
        ("roof:colour", "red", HouseSet::RedRoof),
        ("roof:colour", "#a03c28", HouseSet::RedRoof),
        ("building:material", "brick", HouseSet::Masonry),
    ] {
        let mut land = Land::new();
        land.place(1, (1000.0, 1000.0), 8, 5).tag(5, key, value);
        for seed in 0..8 {
            assert_eq!(land.main_set(seed, 1..41).0, set, "{key}={value}");
        }
    }
    // a tenth of them does not, nor does a grey roof
    for (every, value) in [(10, "red"), (1, "#808080")] {
        let mut land = Land::new();
        land.place(1, (1000.0, 1000.0), 8, 5)
            .tag(every, "roof:colour", value);
        let mains: BTreeSet<HouseSet> = (0..12).map(|seed| land.main_set(seed, 1..41).0).collect();
        assert!(mains.len() >= 2, "{every} {value}: {mains:?}");
    }
}

#[test]
fn high_up_and_in_the_forest_most_villages_are_of_wood() {
    let of_wood = |land: &Land| {
        (0..40)
            .filter(|&seed| land.main_set(seed, 1..41).0 == HouseSet::Timber)
            .count()
    };
    let mut land = Land::new();
    land.place(1, (500.0, 500.0), 8, 5);
    let low = of_wood(&land);
    land.ground = Some(terrain(1024.0, 16.0, |_, _| 700.0));
    let high = of_wood(&land);
    land.ground = None;
    for site in &mut land.read.sites {
        site.setting.forest = true;
    }
    let forest = of_wood(&land);
    assert!(low <= 20, "{low} of 40");
    assert!(high >= 24 && forest >= 24, "{high} and {forest} of 40");
}

#[test]
fn a_farm_and_a_single_house_look_as_the_nearest_place() {
    let mut land = Land::new();
    land.place(1, (1000.0, 1000.0), 8, 5)
        .place(100, (1500.0, 1000.0), 2, 2)
        .place(200, (1000.0, 1500.0), 1, 1);
    for seed in 0..8 {
        let (main, _) = land.main_set(seed, 1..41);
        assert_eq!(land.main_set(seed, 100..104), (main, 4));
        assert_eq!(land.main_set(seed, 200..201), (main, 1));
    }
}

#[test]
fn the_nearest_size_of_the_set_comes_before_another_set() {
    // the wooden houses have no large one, and what fits a large building is red
    let mut land = Land::new();
    land.place(1, (1000.0, 1000.0), 8, 5)
        .tag(2, "building:material", "wood");
    land.models
        .retain(|m| m.path != "timber_large_1" && m.path != "timber_large_2");
    land.models.retain(|m| m.set != Some(HouseSet::Masonry));
    let stands = land.stands(0, 1..41);
    assert!(
        stands.iter().all(|(set, _)| *set == HouseSet::Timber),
        "{stands:?}"
    );
    // a house three times as large is one of brick where these have its size, and never of a third set
    (land.read.sites).push(site(500, (1000.0, 970.0), 30.0, 24.0, A_HOUSE));
    let large = |path, set| of_set(path, Category::House, (30.0, 24.0), set);
    land.models.push(large("red_hall", HouseSet::RedRoof));
    assert_eq!(land.main_set(0, 500..501).0, HouseSet::Timber);
    land.models.push(large("brick_hall", HouseSet::Masonry));
    assert_eq!(
        land.stands(0, 500..501),
        [(HouseSet::Masonry, "brick_hall".to_string())]
    );
}

#[test]
fn where_town_houses_stand_in_a_row_they_are_the_guests_of_the_quarter() {
    let mut land = Land::new();
    land.place(1, (1000.0, 1000.0), 10, 7);
    for set in [HouseSet::TownA, HouseSet::TownB, HouseSet::TownC] {
        for (size, sides) in [("narrow", (10.0, 8.0)), ("wide", (17.0, 13.0))] {
            let path = format!("{}_{size}", set.id());
            land.models
                .push(of_set(&path, Category::RowHouse, sides, set));
        }
    }
    let sets = |land: &Land, seed| -> BTreeSet<HouseSet> {
        (land.stands(seed, 1..500).into_iter())
            .map(|(set, _)| set)
            .collect()
    };
    assert!(sets(&land, 1).contains(&HouseSet::Masonry));
    // three houses wall to wall at the edge of the town
    for (n, width) in [(0, 17.0), (1, 9.0), (2, 17.0)] {
        let at = (1000.0 + 13.0 * f64::from(n), 970.0);
        (land.read.sites).push(site(300 + i64::from(n), at, width, 8.5, A_HOUSE));
    }
    for seed in 0..8 {
        let (main, _) = land.main_set(seed, 1..71);
        let found = sets(&land, seed);
        assert_eq!(
            found.len(),
            2,
            "the main set and one of the town: {found:?}"
        );
        assert!(
            found.contains(&main) && !found.contains(&HouseSet::Masonry),
            "{found:?}"
        );
    }
}

#[test]
fn buildings_larger_than_every_house_are_not_all_the_same_one() {
    let mut land = Land::new();
    land.climate = Climate::Dry;
    land.place(1, (1000.0, 1000.0), 4, 3);
    for one in &mut land.read.sites {
        one.rect.half = (17.0, 13.0);
    }
    land.models = [(20.0, 15.0), (17.0, 14.0), (16.0, 13.0), (9.0, 7.0)]
        .iter()
        .enumerate()
        .map(|(n, sides)| {
            of_set(
                &format!("flat_{n}"),
                Category::House,
                *sides,
                HouseSet::TownD,
            )
        })
        .collect();
    let mut count: BTreeMap<String, usize> = BTreeMap::new();
    for (_, path) in land.stands(1, 1..13) {
        *count.entry(path).or_default() += 1;
    }
    assert!(count.values().all(|n| *n <= 7), "{count:?}");
    assert!(
        count.len() == 3 && !count.contains_key("flat_3"),
        "{count:?}"
    );
}

#[test]
fn an_inn_and_the_largest_houses_are_the_guests() {
    let mut land = Land::new();
    land.place(1, (1000.0, 1000.0), 4, 3);
    // one small house is an inn
    land.read.sites[3].inside = vec![tags_of(&[("tourism", "guest_house")])];
    for seed in 0..8 {
        let guests: Vec<String> = (land.stands(seed, 1..13).into_iter())
            .filter(|(set, _)| *set == HouseSet::Masonry)
            .map(|(_, path)| path)
            .collect();
        assert_eq!(guests.len(), 3, "{guests:?}");
        assert!(guests[0].starts_with("masonry_large") || guests[0].starts_with("masonry_small"));
        let large = guests
            .iter()
            .filter(|p| p.starts_with("masonry_large"))
            .count();
        assert_eq!(large, 2, "{guests:?}");
    }
}

#[test]
fn a_large_road_parts_a_town_and_a_small_one_does_not() {
    // two halves of 72 houses, 40 m apart
    let differ = |highway: &str| {
        let mut land = Land::new();
        land.place(1, (1000.0, 1000.0), 9, 8)
            .place(100, (1280.0, 1000.0), 9, 8);
        land.ways.push(OsmWay {
            id: 7,
            tags: tags_of(&[("highway", highway)]),
            nodes: vec![1, 2],
            points: vec![(1260.0, 800.0), (1260.0, 1500.0)],
        });
        (0..20)
            .filter(|&seed| {
                let (west, n) = land.main_set(seed, 1..73);
                let (east, m) = land.main_set(seed, 100..172);
                assert!(n >= 54 && m >= 54, "{n} and {m}");
                west != east
            })
            .count()
    };
    assert!(differ("primary") >= 4);
    assert_eq!(differ("residential"), 0);
}

#[test]
fn a_dry_country_has_flat_roofs_and_plain_town_houses_only_where_these_have_no_size() {
    let mut land = Land::new();
    land.climate = Climate::Dry;
    land.place(1, (1000.0, 1000.0), 10, 7);
    for one in &mut land.models {
        one.climate = Some(ModelClimate::Temperate);
    }
    let dry = |path, category, sides| BuildingModel {
        climate: Some(ModelClimate::Dry),
        ..of_set(path, category, sides, HouseSet::TownD)
    };
    land.models.extend([
        dry("flat_small", Category::House, (11.0, 9.0)),
        dry("flat_large", Category::House, (16.0, 12.0)),
        dry("flat_row", Category::RowHouse, (16.0, 12.0)),
        of_set(
            "plain_row",
            Category::RowHouse,
            (10.0, 8.0),
            HouseSet::TownC,
        ),
        of_set(
            "plain_wide",
            Category::RowHouse,
            (17.0, 13.0),
            HouseSet::TownC,
        ),
    ]);
    let sets: BTreeSet<HouseSet> = (land.stands(1, 1..71).into_iter())
        .map(|(set, _)| set)
        .collect();
    assert_eq!(sets, BTreeSet::from([HouseSet::TownD]));
    // a pair wall to wall at each end of the town: a large one and a narrow one
    land.read
        .sites
        .push(site(300, (1000.0, 970.0), 17.0, 13.0, A_HOUSE));
    land.read
        .sites
        .push(site(301, (1013.0, 970.0), 9.0, 7.0, A_HOUSE));
    let rows: Vec<String> = (land.stands(1, 300..302).into_iter())
        .map(|(_, path)| path)
        .collect();
    assert_eq!(rows, ["flat_row", "plain_row"]);
}

#[test]
fn what_stands_in_for_a_house_is_of_its_set_or_of_its_place() {
    let all = houses_of_all_sets();
    let set = ModelSet::new(&all);
    let wall = site(1, (0.0, 0.0), 15.0, 12.0, A_HOUSE).rect;
    let sets = |first: &str, look| -> Vec<HouseSet> {
        let first = all.iter().find(|m| m.path == first).into_iter();
        let mut found: Vec<HouseSet> = first
            .flat_map(|first| stand_ins(first, &wall, false, look, &set))
            .filter_map(|m| m.set)
            .collect();
        found.dedup();
        found
    };
    // models of one size stand for each other, so that a size comes once, from the first set that has it
    assert_eq!(
        sets("timber_large_1", Some(HouseSet::Timber)),
        [HouseSet::Timber]
    );
    assert_eq!(
        sets("masonry_large_1", Some(HouseSet::Painted)),
        [HouseSet::Masonry]
    );
    let large: Vec<BuildingModel> = (all.iter())
        .filter(|m| m.set != Some(HouseSet::Masonry) || m.path == "masonry_large_1")
        .cloned()
        .collect();
    let set = ModelSet::new(&large);
    let first = large.iter().filter(|m| m.set == Some(HouseSet::Masonry));
    for look in [HouseSet::Timber, HouseSet::Painted, HouseSet::RedRoof] {
        let of: BTreeSet<Option<HouseSet>> = (first.clone())
            .flat_map(|first| stand_ins(first, &wall, false, Some(look), &set))
            .map(|m| m.set)
            .collect();
        assert_eq!(of, BTreeSet::from([Some(look)]));
    }
    // a landmark stays, whatever its look is
    let of: BTreeSet<Option<HouseSet>> = (first.clone())
        .flat_map(|first| stand_ins(first, &wall, true, Some(HouseSet::TownA), &set))
        .map(|m| m.set)
        .collect();
    assert!(!of.is_empty());
}
