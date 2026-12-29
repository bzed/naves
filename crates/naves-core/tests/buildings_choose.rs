// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The built-up ground of a village or a town, which its budget is made of (design 6.4, rule 1).
//!
//! Positions are map metres east and north of the middle of the map; the houses keep their real size there.

use naves_core::buildings::{Site, built_up_m2};

#[path = "common/buildings.rs"]
mod buildings;

use buildings::site;

const HOUSE: &[(&str, &str)] = &[("building", "yes")];

/// What a 10 x 10 m house alone comes to, in square metres: grown by 25 m it is a 60 x 60 m square with its corners
/// rounded at 25 m, and shrunk by 15 m that is the same house grown by 10 m, a 30 x 30 m square with its corners
/// rounded at 10 m. The rounding takes the four quarter circles the square has not: (4 - pi) * 10² = 85.8 m², so
/// 900 - 85.8 = 814.2 m².
const ONE_HOUSE_M2: f64 = 814.2;

/// The ground of these houses, with no water.
fn ground(sites: &[Site]) -> f64 {
    let all: Vec<usize> = (0..sites.len()).collect();
    built_up_m2(sites, &all, &|_| false)
}

#[test]
fn built_up_ground_of_one_house() {
    let sites = [site(1, (0.0, 0.0), 10.0, 10.0, HOUSE)];
    let area = ground(&sites);
    assert!(
        (area - ONE_HOUSE_M2).abs() <= ONE_HOUSE_M2 * 0.05,
        "{area} against {ONE_HOUSE_M2}"
    );
}

#[test]
fn two_houses_30_m_apart_are_one_ground() {
    // 10 x 10 m each, the walls 30 m apart: the growth of 25 m reaches 20 m into the gap from each side, so the whole
    // yard between them is one ground and stays built-up ground. Alone the two are 2 * 814.2 = 1628 m²; the ground of
    // the definition on a 0.25 m grid is 1859 m², 14 % more, and less than the two grounds plus the yard.
    let sites = [
        site(1, (-20.0, 0.0), 10.0, 10.0, HOUSE),
        site(2, (20.0, 0.0), 10.0, 10.0, HOUSE),
    ];
    let area = ground(&sites);
    assert!(area > 2.0 * ONE_HOUSE_M2, "{area} is the two alone or less");
    assert!(
        (area - 1859.0).abs() <= 1859.0 * 0.05,
        "{area} against 1859"
    );
}

#[test]
fn two_houses_far_apart_are_two() {
    // 200 m apart no growth of the one comes near the other, so the ground is twice that of one house
    let sites = [
        site(1, (-100.0, 0.0), 10.0, 10.0, HOUSE),
        site(2, (100.0, 0.0), 10.0, 10.0, HOUSE),
    ];
    let area = ground(&sites);
    let two = 2.0 * ONE_HOUSE_M2;
    assert!((area - two).abs() <= two * 0.05, "{area} against {two}");
}

#[test]
fn built_up_ground_leaves_out_the_lake() {
    // the ground of one 10 x 10 m house is symmetric about both axes, so a lake over its north half takes exactly half
    // of it away
    let sites = [site(1, (0.0, 0.0), 10.0, 10.0, HOUSE)];
    let area = built_up_m2(&sites, &[0], &|(_, north)| north > 0.0);
    let half = ONE_HOUSE_M2 / 2.0;
    assert!((area - half).abs() <= half * 0.08, "{area} against {half}");
    // and a lake over all of it leaves nothing
    assert_eq!(built_up_m2(&sites, &[0], &|_| true), 0.0);
}

#[test]
fn built_up_ground_does_not_depend_on_the_order() {
    let sites: Vec<Site> = (0..5_i64)
        .map(|i| {
            let east = 22.0 * f64::from(u32::try_from(i).unwrap());
            let north = 6.0 * f64::from(u32::try_from(i % 2).unwrap());
            site(i + 1, (east, north), 10.0, 8.0, HOUSE)
        })
        .collect();
    let forward: Vec<usize> = (0..sites.len()).collect();
    let mut backward = forward.clone();
    backward.reverse();
    let there = built_up_m2(&sites, &forward, &|_| false);
    assert_eq!(
        there.to_bits(),
        built_up_m2(&sites, &backward, &|_| false).to_bits()
    );
    // the same houses in another order too
    let mut turned: Vec<Site> = sites.clone();
    turned.reverse();
    let members: Vec<usize> = (0..sites.len()).rev().collect();
    assert_eq!(
        there.to_bits(),
        built_up_m2(&turned, &members, &|_| false).to_bits()
    );
}

#[test]
fn a_turned_house_has_the_ground_of_an_unturned_one() {
    // 40 x 10 m, whose box on the grid is another one when it is turned
    let straight = [site(1, (0.0, 0.0), 40.0, 10.0, HOUSE)];
    let want = ground(&straight);
    for degrees in [30.0_f64, 45.0, 90.0, 135.0] {
        let mut turned = straight.clone();
        turned[0].rect.along = (degrees.to_radians().cos(), degrees.to_radians().sin());
        let area = ground(&turned);
        assert!(
            (area - want).abs() <= want * 0.05,
            "turned by {degrees}: {area} against {want}"
        );
    }
}

#[test]
fn no_members_is_no_ground() {
    let sites = [site(1, (0.0, 0.0), 10.0, 10.0, HOUSE)];
    assert_eq!(built_up_m2(&sites, &[], &|_| false), 0.0);
    assert_eq!(built_up_m2(&[], &[0], &|_| false), 0.0);
    // a member that is no site
    assert_eq!(built_up_m2(&sites, &[7], &|_| false), 0.0);
}

#[test]
fn values_that_are_no_numbers_do_no_harm() {
    let mut sites = [site(1, (0.0, 0.0), 10.0, 10.0, HOUSE)];
    sites[0].rect.centre = (f64::NAN, 0.0);
    assert_eq!(ground(&sites), 0.0);
    sites[0].rect.centre = (f64::INFINITY, 0.0);
    assert_eq!(ground(&sites), 0.0);
    // a building that is a whole map wide is no panic but no ground either
    sites[0].rect.centre = (0.0, 0.0);
    sites[0].rect.half = (1.0e7, 1.0e7);
    assert!(ground(&sites).is_finite());
}
