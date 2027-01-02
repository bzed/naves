// SPDX-FileCopyrightText: 2027 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Which models a building may get at all: what it is, where it stands and what stands around it (design 2027-01-02,
//! parts 1 and 2).

use naves_core::buildings::{Purpose, purposes};

#[path = "common/buildings.rs"]
mod buildings;
use buildings::{site, tags_of};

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
