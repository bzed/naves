// SPDX-FileCopyrightText: 2027 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Which models a building may get at all: what it is, where it stands and what stands around it (design 2027-01-02,
//! parts 1 and 2).

use std::collections::BTreeSet;

use naves_core::buildings::{
    BuildingModel, Category, GroupKind, HouseSet, Landuse, ModelClimate, ModelSet, PlaceKind,
    Purpose, Role, Site, Standing, Suits, SuitsInput, category, provisional, purposes, smaller,
    stand_ins, suits, vary,
};
use naves_core::climate::Climate;
use naves_core::heightmap::Heightmap;
use naves_core::project::Scale;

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
        (stand_ins(first, &wall, false, &set).iter())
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
    assert_eq!(
        of(Category::Church, &plain, GroupKind::Village),
        Some("church")
    );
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
    let found: Vec<&str> = (stand_ins(&first, &wall, false, &set).iter())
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
