// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The built-up ground of a village or a town, which its budget is made of (design 6.4, rule 1), and who of its
//! buildings stays (6.4, rules 1 to 9).
//!
//! Positions are map metres east and north of the middle of the map; the houses keep their real size there.

#![expect(
    clippy::indexing_slicing,
    reason = "test code; indexing a list of a known length is the point"
)]

use std::collections::BTreeMap;

use naves_core::buildings::{
    BuildingId, Candidate, Foot, Role, SideId, Site, built_up_m2, choose, settle,
};
use naves_core::flat::{Point, Rect, push};
use proptest::prelude::*;

#[path = "common/buildings.rs"]
mod buildings;

use buildings::{EAST, site};

const HOUSE: &[(&str, &str)] = &[("building", "yes")];
const CHURCH: &[(&str, &str)] = &[("building", "church")];
const SHED: &[(&str, &str)] = &[("building", "shed")];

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

// ---- who stays (design 6.4, rules 1 to 9) ---------------------------------------------------------------------------

/// The gap between two buildings of a village or a town, in metres between their outlines at their scaled places; 0
/// when they touch or one holds the other.
fn apart(a: &Rect, b: &Rect) -> f64 {
    if push(a, b, 0.0).is_some() {
        return 0.0;
    }
    let mut least = f64::INFINITY;
    for corner in a.corners() {
        least = least.min(b.distance(corner));
    }
    for corner in b.corners() {
        least = least.min(a.distance(corner));
    }
    least
}

/// The gap the rules keep between two buildings of a side, in metres.
const GAP_M: f64 = 4.0;

/// A village or a town: the sites, the candidates that point into them, and the length of each side.
#[derive(Default)]
struct Group {
    sites: Vec<Site>,
    cands: Vec<Candidate>,
    side_len: BTreeMap<SideId, f64>,
}

impl Group {
    fn new() -> Self {
        Group::default()
    }

    /// A building `id` of `w` by `d` metres around `at`, in `role`, of the yard.
    fn add(&mut self, id: i64, at: Point, w: f64, d: f64, role: Role) -> usize {
        self.place(id, at, w, d, role, None)
    }

    /// The same on the side `stretch` of a street, at `along_m` along it.
    #[expect(
        clippy::too_many_arguments,
        reason = "a helper that puts a building on a street in one line"
    )]
    fn on(
        &mut self,
        id: i64,
        at: Point,
        w: f64,
        d: f64,
        role: Role,
        stretch: &str,
        along_m: f64,
    ) -> usize {
        self.place(id, at, w, d, role, Some((stretch, along_m)))
    }

    fn place(
        &mut self,
        id: i64,
        at: Point,
        w: f64,
        d: f64,
        role: Role,
        foot: Option<(&str, f64)>,
    ) -> usize {
        let tags = match role {
            Role::Landmark => CHURCH,
            Role::Outbuilding => SHED,
            Role::Main => HOUSE,
        };
        self.sites.push(site(id, at, w, d, tags));
        self.cands.push(Candidate {
            site: self.sites.len() - 1,
            role,
            wanted: false,
            outline: Rect {
                centre: at,
                along: EAST,
                half: (w / 2.0, d / 2.0),
            },
            front_m: w,
            foot: foot.map(|(stretch, along_m)| Foot {
                side: SideId {
                    stretch: stretch.to_string(),
                    left: true,
                },
                along_m,
                away_m: 5.0,
            }),
        });
        self.cands.len() - 1
    }

    /// The user asked for this one.
    fn want(&mut self, at: usize) {
        self.cands[at].wanted = true;
    }

    /// The side `stretch` of a street is this long, in map metres.
    fn len(&mut self, stretch: &str, m: f64) {
        self.side_len.insert(
            SideId {
                stretch: stretch.to_string(),
                left: true,
            },
            m,
        );
    }

    fn pick(&self, budget_m2: f64) -> Vec<bool> {
        choose(&self.cands, &self.sites, budget_m2, &self.side_len, GAP_M)
    }

    /// The number of the building `at` is for, as OpenStreetMap writes it.
    fn number(&self, at: usize) -> i64 {
        match self.sites[self.cands[at].site].id {
            BuildingId::Way(n) => n,
            BuildingId::Relation(n) => -n,
        }
    }

    /// The indices of those of `role` that stay.
    fn kept(&self, chosen: &[bool], role: Role) -> Vec<usize> {
        (0..self.cands.len())
            .filter(|&i| chosen[i] && self.cands[i].role == role)
            .collect()
    }

    /// What the buildings of `role` that stay cover, in square metres of their outlines.
    fn kept_m2(&self, chosen: &[bool], role: Role) -> f64 {
        self.kept(chosen, role)
            .into_iter()
            .map(|i| {
                let half = self.cands[i].outline.half;
                4.0 * half.0 * half.1
            })
            .sum()
    }

    /// What the buildings that stay cover, in square metres of their outlines.
    fn kept_all_m2(&self, chosen: &[bool]) -> f64 {
        (0..self.cands.len())
            .filter(|&i| chosen[i])
            .map(|i| {
                let half = self.cands[i].outline.half;
                4.0 * half.0 * half.1
            })
            .sum()
    }

    /// What all buildings cover, in square metres of their outlines.
    fn all_m2(&self) -> f64 {
        (0..self.cands.len())
            .map(|i| {
                let half = self.cands[i].outline.half;
                4.0 * half.0 * half.1
            })
            .sum()
    }

    /// How long the fronts of the main buildings and landmarks that stay on `stretch` are, with the gaps between them.
    fn length_of(&self, chosen: &[bool], stretch: &str) -> f64 {
        let mut on: Vec<&Candidate> = (0..self.cands.len())
            .filter(|&i| {
                chosen[i]
                    && self.cands[i].role != Role::Outbuilding
                    && self.cands[i]
                        .foot
                        .as_ref()
                        .is_some_and(|f| f.side.stretch == stretch)
            })
            .map(|i| &self.cands[i])
            .collect();
        on.sort_by(|a, b| {
            let along = |c: &Candidate| c.foot.as_ref().map_or(0.0, |f| f.along_m);
            along(a).total_cmp(&along(b))
        });
        let fronts: f64 = on.iter().map(|c| c.front_m.max(0.0)).sum();
        fronts + GAP_M * f64::from(u32::try_from(on.len().saturating_sub(1)).unwrap_or(u32::MAX))
    }
}

#[test]
fn the_dense_stretch_is_thinned_first() {
    // one side of 120 m: three 8 x 8 m houses wall to wall at 10, 18 and 26 m along it, two 20 x 25 m ones at 60 and
    // 100 m, and four 5 x 8 m sheds 4 m behind the walls of the first three and of the house at 60. The outlines cover
    // 1352 m² of the map against a budget of 1330, so the 1064 m² of the main part are 288 m² short: two of the 1192 m²
    // of the main buildings have to go. The dense two are cheapest to lose — the middle one leaves a gap of 0 m, the
    // first one 6 m to the end of the side and 4 m to its neighbour (cost 0 and 80) — while the big ones would leave 32
    // and 24 m of free street (cost 715 and 671).
    let mut group = Group::new();
    for (n, along) in [10.0, 18.0, 26.0].into_iter().enumerate() {
        let id = i64::try_from(n).unwrap() + 1;
        group.on(id, (along, -8.0), 8.0, 8.0, Role::Main, "s", along);
    }
    for (n, along) in [60.0, 100.0].into_iter().enumerate() {
        let id = i64::try_from(n).unwrap() + 4;
        group.on(id, (along, -10.0), 20.0, 25.0, Role::Main, "s", along);
    }
    // behind the two small houses that stay and behind the two big ones, so that no shed finds two buildings beside it
    for (n, (along, away)) in [(10.0, -20.0), (26.0, -20.0), (60.0, -30.0), (100.0, -30.0)]
        .into_iter()
        .enumerate()
    {
        group.add(
            i64::try_from(n).unwrap() + 11,
            (along, away),
            5.0,
            8.0,
            Role::Outbuilding,
        );
    }
    group.len("s", 120.0);
    let chosen = group.pick(1330.0);
    assert!(
        !chosen[0] && !chosen[1] && chosen[2],
        "the dense stretch stays: {chosen:?}"
    );
    assert!(
        chosen[3] && chosen[4],
        "a big house went instead of a small one: {chosen:?}"
    );
    // and every shed stays: the outbuildings are 160 m² of the 266 m² the 20 % part holds
    for at in 5..9 {
        assert!(chosen[at], "a shed went: {chosen:?}");
    }
}

#[test]
fn small_houses_do_not_all_go_for_a_big_one() {
    // five 6 x 6 m houses 2 m apart, one 20 x 25 m house 65 m further on, and four 5 x 8 m sheds behind the small ones:
    // 840 m² of the map against a budget of 805. The 644 m² of the main part hold all but 36 m², so one main building
    // has to go: a small one costs 6 * 4 = 24, the big one 500^0.5 * 135 = 3018.
    let mut group = Group::new();
    for (n, along) in [10.0, 18.0, 26.0, 34.0, 42.0].into_iter().enumerate() {
        let id = i64::try_from(n).unwrap() + 1;
        group.on(id, (along, -8.0), 6.0, 6.0, Role::Main, "s", along);
    }
    group.on(6, (120.0, -8.0), 20.0, 25.0, Role::Main, "s", 120.0);
    for (n, along) in [10.0, 18.0, 26.0, 34.0].into_iter().enumerate() {
        group.add(
            i64::try_from(n).unwrap() + 7,
            (along, -18.0),
            5.0,
            8.0,
            Role::Outbuilding,
        );
    }
    group.len("s", 200.0);
    let chosen = group.pick(805.0);
    assert!(chosen[5], "the big house went: {chosen:?}");
    assert_eq!(
        group.kept(&chosen, Role::Main).len(),
        5,
        "one of six should have gone: {chosen:?}"
    );
    // and it was a small one
    let smalls = (0..5).filter(|&i| chosen[i]).count();
    assert_eq!(smalls, 4, "{chosen:?}");
}

#[test]
fn nine_large_houses_far_apart_each_with_a_shed_lose_none() {
    // nine 20 x 25 m houses 60 m apart, each with its 10 x 8 m shed 7 m behind its wall: nothing is crowded and the
    // budget holds all of it, so nothing goes; the one shed of each house is one of its two.
    let mut group = Group::new();
    for n in 0..9 {
        let along = 30.0 + 60.0 * f64::from(n);
        let id = i64::from(n) * 2 + 1;
        group.on(id, (along, 0.0), 20.0, 25.0, Role::Main, "s", along);
        group.add(id + 1, (along + 22.0, -18.0), 10.0, 8.0, Role::Outbuilding);
    }
    group.len("s", 540.0);
    let chosen = group.pick(6000.0);
    assert!(
        chosen.iter().all(|&kept| kept),
        "something went: {chosen:?}"
    );
}

#[test]
fn a_group_under_its_budget_loses_nothing() {
    // six 10 x 10 m houses wall to wall, 600 m² of them, in a group whose budget is 5000: neither the crowding nor
    // the 80 / 20 split takes anything, they are under the budget.
    let mut group = Group::new();
    for n in 0..6 {
        let along = 5.0 + 10.0 * f64::from(n);
        group.on(
            i64::from(n) + 1,
            (along, -8.0),
            10.0,
            10.0,
            Role::Main,
            "s",
            along,
        );
    }
    group.len("s", 100.0);
    let chosen = group.pick(5000.0);
    assert!(
        chosen.iter().all(|&kept| kept),
        "something went: {chosen:?}"
    );
}

#[test]
fn a_landmark_over_the_budget_stays() {
    // a 30 x 40 m church with four crowded houses round it, in a group whose budget is 10 m²: the houses go, the
    // church stays, and the group stays over its budget because nobody else can go.
    let mut group = Group::new();
    group.add(1, (0.0, 0.0), 30.0, 40.0, Role::Landmark);
    group.add(2, (25.0, 0.0), 10.0, 10.0, Role::Main);
    group.add(3, (25.0, 12.0), 10.0, 10.0, Role::Main);
    group.add(4, (25.0, -12.0), 10.0, 10.0, Role::Main);
    group.add(5, (37.0, 0.0), 10.0, 10.0, Role::Main);
    let chosen = group.pick(10.0);
    assert!(chosen[0], "the church went: {chosen:?}");
    assert_eq!(group.kept(&chosen, Role::Main).len(), 0, "{chosen:?}");
    assert!(group.kept_m2(&chosen, Role::Landmark) > 10.0);
}

#[test]
fn a_wanted_house_over_the_budget_stays() {
    // the same group, but the user asked for one of the houses
    let mut group = Group::new();
    group.add(1, (0.0, 0.0), 30.0, 40.0, Role::Landmark);
    group.add(2, (25.0, 0.0), 10.0, 10.0, Role::Main);
    group.add(3, (25.0, 12.0), 10.0, 10.0, Role::Main);
    group.add(4, (25.0, -12.0), 10.0, 10.0, Role::Main);
    group.add(5, (37.0, 0.0), 10.0, 10.0, Role::Main);
    group.want(2);
    let chosen = group.pick(10.0);
    assert!(chosen[0], "the church went: {chosen:?}");
    assert!(chosen[2], "the wanted house went: {chosen:?}");
    assert_eq!(
        group
            .kept(&chosen, Role::Main)
            .into_iter()
            .collect::<Vec<_>>(),
        vec![2],
        "{chosen:?}"
    );
}

#[test]
fn the_budget_is_80_to_20() {
    // ten 10 x 10 m houses 11 m apart (1000 m² of outline) and two 5 x 4 m sheds each, in a group of 1000 m²: 800 m²
    // of main buildings stay and 200 m² of outbuildings, that is 8 houses and 10 sheds.
    let mut group = Group::new();
    for n in 0..10 {
        let along = 5.0 + 11.0 * f64::from(n);
        group.on(
            i64::from(n) + 1,
            (along, 0.0),
            10.0,
            10.0,
            Role::Main,
            "s",
            along,
        );
        let id = i64::from(n) * 2 + 11;
        group.add(id, (along, -8.0), 5.0, 4.0, Role::Outbuilding);
        group.add(id + 1, (along, -14.0), 5.0, 4.0, Role::Outbuilding);
    }
    group.len("s", 200.0);
    let chosen = group.pick(1000.0);
    assert_eq!(
        group.kept(&chosen, Role::Main).len(),
        8,
        "main buildings: {chosen:?}"
    );
    assert_eq!(
        group.kept(&chosen, Role::Outbuilding).len(),
        10,
        "outbuildings: {chosen:?}"
    );
    assert!((group.kept_m2(&chosen, Role::Main) - 800.0).abs() < 1e-6);
    assert!((group.kept_m2(&chosen, Role::Outbuilding) - 200.0).abs() < 1e-6);
}

#[test]
fn three_sheds_of_one_house_are_two() {
    // one 10 x 10 m house and three sheds 1, 2.5 and 12.5 m from its wall, in a group well under its budget: the two
    // nearest stay, the third goes.
    let mut group = Group::new();
    group.add(1, (0.0, 0.0), 10.0, 10.0, Role::Main);
    group.add(2, (0.0, -8.0), 5.0, 4.0, Role::Outbuilding);
    group.add(3, (10.0, -6.0), 5.0, 4.0, Role::Outbuilding);
    group.add(4, (-20.0, 0.0), 5.0, 4.0, Role::Outbuilding);
    let chosen = group.pick(10_000.0);
    assert!(chosen[0], "the house went: {chosen:?}");
    assert!(
        chosen[1] && chosen[2],
        "the two nearest sheds should stay: {chosen:?}"
    );
    assert!(!chosen[3], "the third shed stayed: {chosen:?}");
}

#[test]
fn a_house_of_no_area_goes_even_under_the_budget() {
    // a real ground that is no number is not a small ground: rule 9 takes the house out, whatever the budget holds
    let pick = |area: f64| {
        let mut group = Group::new();
        let at = group.add(1, (0.0, 0.0), 10.0, 10.0, Role::Main);
        group.sites[group.cands[at].site].area_m2 = area;
        (group.cands[at].site, group.pick(1000.0)[at])
    };
    assert!(!pick(f64::NAN).1, "a house of no area stayed");
    assert!(!pick(f64::INFINITY).1, "a house of no area stayed");
    assert!(!pick(f64::NEG_INFINITY).1, "a house of no area stayed");
    // the control: a finite one of the same size stays
    assert!(pick(100.0).1, "a house of 100 m² went");
    // rule 1 holds: the user's word and a landmark stay whatever their ground says
    for role in [Role::Landmark, Role::Main] {
        let mut group = Group::new();
        let at = group.add(1, (0.0, 0.0), 10.0, 10.0, role);
        let site = group.cands[at].site;
        group.sites[site].area_m2 = f64::NAN;
        if role == Role::Main {
            group.want(at);
        }
        assert!(group.pick(1000.0)[at], "{role:?} of no area went");
    }
}

#[test]
fn a_side_holds_no_more_than_its_length() {
    // five 10 x 6 m houses on a side of 30 m, in a group well under its budget: fronts and gaps come to 66 m, so three
    // go although nobody is within reach of a budget. What is left is 10 + 4 + 10 = 24 m.
    let mut group = Group::new();
    for n in 0..5 {
        let along = 6.0 + 10.0 * f64::from(n);
        group.on(
            i64::from(n) + 1,
            (along, -8.0),
            10.0,
            6.0,
            Role::Main,
            "s",
            along,
        );
    }
    group.len("s", 30.0);
    let chosen = group.pick(1_000_000.0);
    assert!(
        chosen[0] && chosen[1] && !chosen[2] && !chosen[3] && !chosen[4],
        "{chosen:?}"
    );
    assert!(group.length_of(&chosen, "s") <= 30.0);
}

#[test]
fn what_a_side_cannot_use_goes_to_the_others() {
    // side a: ten 20 x 20 m houses (4000 m² of outline) on a side of 24 m, which holds one of them. Side b: ten
    // 10 x 10 m houses (1000 m²) on a side of 400 m, which holds all. The main budget is 2000 m²: by area a would get
    // 1600 and b 400, but a can use only 400, so b gets 1600 and uses 1000; the rest stays unused.
    let mut group = Group::new();
    let mut a = Vec::new();
    let mut b = Vec::new();
    for n in 0..10 {
        let along = 10.0 + 20.0 * f64::from(n);
        a.push(group.on(
            i64::from(n) + 1,
            (along, -20.0),
            20.0,
            20.0,
            Role::Main,
            "a",
            along,
        ));
        let along = 6.0 + 10.0 * f64::from(n);
        b.push(group.on(
            i64::from(n) + 11,
            (along, 20.0),
            10.0,
            10.0,
            Role::Main,
            "b",
            along,
        ));
    }
    group.len("a", 24.0);
    group.len("b", 400.0);
    let chosen = group.pick(2500.0);
    assert_eq!(
        a.iter().filter(|&&i| chosen[i]).count(),
        1,
        "side a: {chosen:?}"
    );
    assert_eq!(
        b.iter().filter(|&&i| chosen[i]).count(),
        10,
        "side b: {chosen:?}"
    );
}

#[test]
fn density_0_keeps_landmarks_only_where_crowded() {
    // a budget of nothing: the church stays, the three crowded houses go, and the house that stands alone 100 m from
    // the next one stays although the formula says it does not fit.
    let mut group = Group::new();
    group.add(1, (0.0, 0.0), 20.0, 20.0, Role::Landmark);
    group.add(2, (100.0, 0.0), 10.0, 10.0, Role::Main);
    group.add(3, (200.0, 0.0), 10.0, 10.0, Role::Main);
    group.add(4, (200.0, 12.0), 10.0, 10.0, Role::Main);
    group.add(5, (212.0, 0.0), 10.0, 10.0, Role::Main);
    let chosen = group.pick(0.0);
    assert!(chosen[0], "the church went: {chosen:?}");
    assert!(chosen[1], "the loose house went: {chosen:?}");
    // of the crowd one stays: with two gone the last one has nobody within 10 m any more, and rule 2 stops there
    assert_eq!(
        (2..5).filter(|&i| chosen[i]).count(),
        1,
        "the crowd: {chosen:?}"
    );
}

#[test]
fn settle_hands_out_the_rest_once() {
    // one side of 300 m: a 10 x 10 m house at 6 m, a 6 x 6 m one at 16 m, and 10 x 10 m ones at 26, 100 and 200 m
    // (436 m² of outline). A budget of 375 m² leaves a main part of 300 m², so two go: the 6 x 6 m one (cost 6 * 4 = 24)
    // and then the 10 x 10 m one at 6 m (cost 10 * 3 = 30, the 20 m to the end of the side and 2 m to its neighbour).
    let mut group = Group::new();
    group.on(1, (6.0, -20.0), 10.0, 10.0, Role::Main, "s", 6.0);
    group.on(2, (16.0, -20.0), 6.0, 6.0, Role::Main, "s", 16.0);
    group.on(3, (26.0, -20.0), 10.0, 10.0, Role::Main, "s", 26.0);
    group.on(4, (100.0, -20.0), 10.0, 10.0, Role::Main, "s", 100.0);
    group.on(5, (200.0, -20.0), 10.0, 10.0, Role::Main, "s", 200.0);
    group.len("s", 300.0);
    let chosen = group.pick(375.0);
    assert!(
        !chosen[0] && !chosen[1] && chosen[2] && chosen[3] && chosen[4],
        "before settle: {chosen:?}"
    );

    // 120 m² more than what stays: the one whose loss costs most comes back first (20 x 11 = 220 against 6 x 13 = 78)
    // and leaves 20 m², too little for the small one
    let mut again = chosen.clone();
    settle(
        &mut again,
        &group.cands,
        &group.sites,
        420.0,
        &group.side_len,
        GAP_M,
    );
    assert!(
        again[0] && !again[1] && again[2] && again[3] && again[4],
        "the small budget: {again:?}"
    );

    // with 245 m² more both come back, the greater loss first, and then the budget is used
    let mut again = chosen.clone();
    settle(
        &mut again,
        &group.cands,
        &group.sites,
        545.0,
        &group.side_len,
        GAP_M,
    );
    assert!(
        again.iter().all(|&kept| kept),
        "the bigger budget: {again:?}"
    );
}

#[test]
fn settle_gives_an_outbuilding_back() {
    // a chapel with a 10 x 10 m house 4 m in front of it (crowded, so the house may go) and the 5 x 8 m shed of the
    // house 27 m on the other side, further than 25 m from the chapel: in a group of nothing the house goes, and its
    // shed goes with it, as no main building stands within 25 m of it.
    let mut group = Group::new();
    group.add(1, (0.0, 14.0), 10.0, 10.0, Role::Landmark);
    group.add(2, (0.0, 0.0), 10.0, 10.0, Role::Main);
    group.add(3, (0.0, -22.0), 5.0, 8.0, Role::Outbuilding);
    let chosen = group.pick(0.0);
    assert_eq!(chosen, vec![true, false, false], "before settle");

    // a group of 300 m² holds all three: the house comes back and, once more by rule 6, its shed with it
    let mut again = chosen.clone();
    settle(
        &mut again,
        &group.cands,
        &group.sites,
        300.0,
        &group.side_len,
        GAP_M,
    );
    assert_eq!(again, vec![true, true, true], "after settle");
}

#[test]
fn a_group_that_has_room_keeps_its_outbuildings() {
    // two 10 x 10 m houses and two 5 x 8 m sheds each, 360 m² of outline in a group of 600 m²: under its budget, so
    // only "at most two each" holds and no part of the budget is any limit.
    let mut group = Group::new();
    group.add(1, (0.0, 0.0), 10.0, 10.0, Role::Main);
    group.add(2, (30.0, 0.0), 10.0, 10.0, Role::Main);
    for (n, (east, north)) in [(0.0, -9.0), (-8.0, -9.0), (30.0, -9.0), (38.0, -9.0)]
        .into_iter()
        .enumerate()
    {
        group.add(
            i64::try_from(n).unwrap() + 3,
            (east, north),
            5.0,
            8.0,
            Role::Outbuilding,
        );
    }
    let chosen = group.pick(600.0);
    assert!(chosen.iter().all(|&kept| kept), "before settle: {chosen:?}");
    let mut again = chosen.clone();
    settle(
        &mut again,
        &group.cands,
        &group.sites,
        600.0,
        &group.side_len,
        GAP_M,
    );
    assert!(
        again.iter().all(|&kept| kept),
        "settle took outbuildings from a group that has room: {again:?}"
    );
}

#[test]
fn the_parts_lend_to_each_other() {
    // ten 10 x 10 m houses wall to wall (1000 m²) and one shed of 40 m², in a group of 1000 m²: the main part of 800 m²
    // holds eight houses and the shed takes 40 of its 200 m². What the outbuildings cannot use goes to the main
    // buildings after the choice: the whole budget of 1000 m² holds nine houses and the shed (940 m²).
    let mut group = Group::new();
    for n in 0..10 {
        let east = 10.0 * f64::from(n) + 5.0;
        group.add(i64::from(n) + 1, (east, -10.0), 10.0, 10.0, Role::Main);
    }
    group.add(11, (5.0, -22.0), 5.0, 8.0, Role::Outbuilding);
    let chosen = group.pick(1000.0);
    assert_eq!(
        group.kept(&chosen, Role::Main).len(),
        8,
        "before settle: {chosen:?}"
    );
    let mut again = chosen.clone();
    settle(
        &mut again,
        &group.cands,
        &group.sites,
        1000.0,
        &group.side_len,
        GAP_M,
    );
    assert_eq!(
        group.kept(&again, Role::Main).len(),
        9,
        "the outbuilding's unused part was not lent: {again:?}"
    );
    assert!(again[10], "the shed went: {again:?}");
}

#[test]
fn a_yard_house_on_another_ones_place_comes_back_once() {
    // two 10 x 10 m houses on the same place, of which one stays: the one that is out comes back for its lost ground,
    // but not onto the place of the one that stays — a yard has no order, so its outline must keep the 4 m gap.
    let mut group = Group::new();
    group.add(1, (0.0, 0.0), 10.0, 10.0, Role::Main);
    group.add(2, (0.0, 0.0), 10.0, 10.0, Role::Main);
    let chosen = group.pick(0.0);
    assert_eq!(chosen, vec![true, false], "before settle");
    let mut again = chosen.clone();
    settle(
        &mut again,
        &group.cands,
        &group.sites,
        300.0,
        &group.side_len,
        GAP_M,
    );
    assert_eq!(again, vec![true, false], "after settle");
}

#[test]
fn a_house_on_a_street_comes_back_by_its_length() {
    // three 10 x 10 m houses on 4 m of street apart, the first two on each other's place after the choice; a street has
    // an order and the rows are moved along it later, so the length of the side decides and not the outlines.
    let mut group = Group::new();
    for (n, along) in [6.0, 8.0, 10.0].into_iter().enumerate() {
        group.on(
            i64::try_from(n).unwrap() + 1,
            (along, -8.0),
            10.0,
            10.0,
            Role::Main,
            "s",
            along,
        );
    }
    group.len("s", 100.0);
    let chosen = group.pick(0.0);
    assert_eq!(chosen, vec![false, false, true], "before settle");
    let mut again = chosen.clone();
    settle(
        &mut again,
        &group.cands,
        &group.sites,
        300.0,
        &group.side_len,
        GAP_M,
    );
    assert_eq!(
        again,
        vec![true, true, true],
        "a street side comes back by its length"
    );
}

#[test]
fn the_choice_does_not_depend_on_the_input_order() {
    /// One building of a group, as it is built up in either order: id, place, width, depth, role and foot.
    type Planned = (i64, Point, f64, f64, Role, Option<(&'static str, f64)>);
    let mut plan: Vec<Planned> = Vec::new();
    for n in 0..12 {
        let along = 8.0 + 14.0 * f64::from(n);
        let role = match n {
            0 => Role::Landmark,
            9 | 10 => Role::Outbuilding,
            _ => Role::Main,
        };
        let foot = if n == 10 { None } else { Some(("s", along)) };
        plan.push((
            i64::from(n) + 1,
            (along, -10.0 * f64::from(n % 3)),
            8.0 + 2.0 * f64::from(n % 4),
            8.0,
            role,
            foot,
        ));
    }
    let build = |order: &[usize]| {
        let mut group = Group::new();
        for &i in order {
            let (id, at, w, d, role, foot) = plan[i];
            match foot {
                Some((stretch, along)) => {
                    group.on(id, at, w, d, role, stretch, along);
                }
                None => {
                    group.add(id, at, w, d, role);
                }
            }
        }
        group.len("s", 60.0);
        group
    };
    let forward: Vec<usize> = (0..plan.len()).collect();
    let mut backward = forward.clone();
    backward.reverse();
    let (there, back) = (build(&forward), build(&backward));
    let (one, other) = (there.pick(400.0), back.pick(400.0));
    let kept = |group: &Group, chosen: &[bool]| -> Vec<i64> {
        (0..group.cands.len())
            .filter(|&i| chosen[i])
            .map(|i| group.number(i))
            .collect::<Vec<i64>>()
    };
    let mut one = kept(&there, &one);
    let mut other = kept(&back, &other);
    one.sort_unstable();
    other.sort_unstable();
    assert_eq!(one, other);
}

#[test]
fn a_turned_street_thins_like_a_straight_one() {
    // the group of `the_dense_stretch_is_thinned_first` on a street that runs north-east, with the houses turned the
    // same way: only what the houses are to each other and to their side counts, not how the map is drawn
    let mut group = Group::new();
    let (sin, cos) = 30.0_f64.to_radians().sin_cos();
    let at = |along: f64, away: f64| (along * cos - away * sin, along * sin + away * cos);
    for (n, along) in [10.0, 18.0, 26.0].into_iter().enumerate() {
        let id = i64::try_from(n).unwrap() + 1;
        group.on(id, at(along, -8.0), 8.0, 8.0, Role::Main, "s", along);
    }
    for (n, along) in [60.0, 100.0].into_iter().enumerate() {
        let id = i64::try_from(n).unwrap() + 4;
        group.on(id, at(along, -10.0), 20.0, 25.0, Role::Main, "s", along);
    }
    for (n, (along, away)) in [(10.0, -20.0), (26.0, -20.0), (60.0, -30.0), (100.0, -30.0)]
        .into_iter()
        .enumerate()
    {
        group.add(
            i64::try_from(n).unwrap() + 11,
            at(along, away),
            5.0,
            8.0,
            Role::Outbuilding,
        );
    }
    for cand in &mut group.cands {
        cand.outline.along = (cos, sin);
    }
    group.len("s", 120.0);
    let chosen = group.pick(1330.0);
    assert!(
        !chosen[0] && !chosen[1] && chosen[2] && chosen[3] && chosen[4],
        "{chosen:?}"
    );
    // the same two small ones went: 3 * 64 + 2 * 500 m² of outline less 2 * 64 m²
    assert!(
        (group.kept_m2(&chosen, Role::Main) - (1192.0 - 128.0)).abs() < 1e-6,
        "{}",
        group.kept_m2(&chosen, Role::Main)
    );
}

proptest! {
    /// A group of houses, landmarks and outbuildings on random sides: the rules that must hold whatever the input is.
    #[test]
    fn the_rules_hold_on_any_group(
        plan in proptest::collection::vec(
            (
                0.0..300.0_f64,
                0.0..200.0_f64,
                4.0..24.0_f64,
                4.0..20.0_f64,
                0_u8..10,
                0_u8..4,
                0.0..300.0_f64,
                proptest::bool::weighted(0.05),
            ),
            1..12,
        ),
        lengths in proptest::collection::vec(20.0..300.0_f64, 3),
        budget in 0.0..4000.0_f64,
    ) {
        const SIDES: [&str; 3] = ["a", "b", "c"];
        let mut group = Group::new();
        for (n, &(east, north, w, d, kind, side, along, wanted)) in plan.iter().enumerate() {
            let role = match kind {
                0..=5 => Role::Main,
                6..=8 => Role::Outbuilding,
                _ => Role::Landmark,
            };
            let id = i64::try_from(n).unwrap() + 1;
            let at = match side {
                0..=2 => group.on(id, (east, north), w, d, role, SIDES[side as usize], along),
                _ => group.add(id, (east, north), w, d, role),
            };
            if wanted {
                group.want(at);
            }
        }
        for (n, &m) in lengths.iter().enumerate() {
            group.len(SIDES[n], m);
        }
        let chosen = group.pick(budget);

        // rule 1 and 3: landmarks and what the user asked for always stay
        for (n, cand) in group.cands.iter().enumerate() {
            if cand.role == Role::Landmark || cand.wanted {
                prop_assert!(chosen[n], "a landmark or a wanted one went: {n}");
            }
        }

        // rule 5: no side holds more than its length, unless landmarks and wanted ones alone fill it
        for stretch in SIDES {
            let on_side: Vec<usize> = (0..group.cands.len())
                .filter(|&i| {
                    chosen[i]
                        && group.cands[i].role != Role::Outbuilding
                        && group.cands[i].foot.as_ref().is_some_and(|f| f.side.stretch == stretch)
                })
                .collect();
            if on_side.is_empty() {
                continue;
            }
            let only_always = on_side.iter().all(|&i| {
                group.cands[i].role == Role::Landmark || group.cands[i].wanted
            });
            let len = group.side_len[&SideId { stretch: stretch.to_string(), left: true }];
            let holds = group.length_of(&chosen, stretch);
            prop_assert!(
                holds <= len + 1e-6 || only_always,
                "side {stretch} holds {holds} m of {len} m"
            );
        }

        // rules 2 and 3: what stays is over the budget only when a side has nobody left who could go for the crowding
        let kept: f64 = (0..group.cands.len())
            .filter(|&i| chosen[i])
            .map(|i| {
                let half = group.cands[i].outline.half;
                4.0 * half.0 * half.1
            })
            .sum();
        prop_assert!(kept <= group.all_m2() + 1e-6);
        if kept > budget + 1e-6 {
            let loose = |i: usize| {
                !(0..group.cands.len()).any(|j| {
                    j != i
                        && chosen[j]
                        && group.cands[j].role != Role::Outbuilding
                        && apart(&group.cands[i].outline, &group.cands[j].outline) <= 10.0
                })
            };
            // the main buildings that may go, by the side they stand on; the yard has none
            let mut by_side: BTreeMap<Option<(String, bool)>, Vec<usize>> = BTreeMap::new();
            for (i, cand) in group.cands.iter().enumerate() {
                if !chosen[i] || cand.role != Role::Main || cand.wanted {
                    continue;
                }
                let key = cand
                    .foot
                    .as_ref()
                    .map(|foot| (foot.side.stretch.clone(), foot.side.left));
                by_side.entry(key).or_default().push(i);
            }
            // a group of landmarks and wanted ones alone is over the budget with nothing that could go
            if !by_side.is_empty() {
                prop_assert!(
                    by_side.values().any(|mains| mains.iter().all(|&i| loose(i))),
                    "every side could still go over the budget"
                );
            }
        }

        // rule 6: an outbuilding stays only beside a main building that stays, and no more than two at each — of the
        // ones the user did not ask for, which stay wherever they are (rule 1)
        let sheds: Vec<usize> = (0..group.cands.len())
            .filter(|&i| {
                chosen[i] && group.cands[i].role == Role::Outbuilding && !group.cands[i].wanted
            })
            .collect();
        for &i in &sheds {
            let near = (0..group.cands.len())
                .filter(|&j| chosen[j] && group.cands[j].role != Role::Outbuilding)
                .map(|j| apart(&group.cands[i].outline, &group.cands[j].outline))
                .fold(f64::INFINITY, f64::min);
            prop_assert!(near <= 25.0, "outbuilding {i} stays {near} m from any main building");
        }
        let mains = group.kept(&chosen, Role::Main).len() + group.kept(&chosen, Role::Landmark).len();
        prop_assert!(sheds.len() <= 2 * mains, "{} outbuildings for {mains} buildings", sheds.len());

        // rule 8: settle after the choice keeps the same promises, and hands out the rest once
        let mut settled = chosen.clone();
        settle(
            &mut settled,
            &group.cands,
            &group.sites,
            budget,
            &group.side_len,
            GAP_M,
        );
        for (n, cand) in group.cands.iter().enumerate() {
            if cand.role == Role::Landmark || cand.wanted {
                prop_assert!(settled[n], "a landmark or a wanted one went in settle: {n}");
            }
        }
        for stretch in SIDES {
            let on_side: Vec<usize> = (0..group.cands.len())
                .filter(|&i| {
                    settled[i]
                        && group.cands[i].role != Role::Outbuilding
                        && group.cands[i].foot.as_ref().is_some_and(|f| f.side.stretch == stretch)
                })
                .collect();
            if on_side.is_empty() {
                continue;
            }
            let only_always = on_side
                .iter()
                .all(|&i| group.cands[i].role == Role::Landmark || group.cands[i].wanted);
            let len = group.side_len[&SideId { stretch: stretch.to_string(), left: true }];
            let holds = group.length_of(&settled, stretch);
            prop_assert!(
                holds <= len + 1e-6 || only_always,
                "after settle side {stretch} holds {holds} m of {len} m"
            );
        }
        // over the budget only if the choice left it so
        let after = group.kept_all_m2(&settled);
        if after > budget + 1e-6 {
            prop_assert!(
                group.kept_all_m2(&chosen) > budget + 1e-6,
                "settle took the group over its budget: {after} against {budget}"
            );
        }
        let sheds: Vec<usize> = (0..group.cands.len())
            .filter(|&i| {
                settled[i] && group.cands[i].role == Role::Outbuilding && !group.cands[i].wanted
            })
            .collect();
        let mains = group.kept(&settled, Role::Main).len() + group.kept(&settled, Role::Landmark).len();
        prop_assert!(
            sheds.len() <= 2 * mains,
            "{} outbuildings for {mains} buildings after settle",
            sheds.len()
        );

        // rule 9: the answer does not depend on the order of the candidates
        let mut back = Group::new();
        for n in (0..plan.len()).rev() {
            let (east, north, w, d, kind, side, along, wanted) = plan[n];
            let role = match kind {
                0..=5 => Role::Main,
                6..=8 => Role::Outbuilding,
                _ => Role::Landmark,
            };
            let id = i64::try_from(n).unwrap() + 1;
            let at = match side {
                0..=2 => back.on(id, (east, north), w, d, role, SIDES[side as usize], along),
                _ => back.add(id, (east, north), w, d, role),
            };
            if wanted {
                back.want(at);
            }
        }
        for (n, &m) in lengths.iter().enumerate() {
            back.len(SIDES[n], m);
        }
        let reversed = back.pick(budget);
        let mut back_settled = reversed.clone();
        settle(
            &mut back_settled,
            &back.cands,
            &back.sites,
            budget,
            &back.side_len,
            GAP_M,
        );
        let mut one: Vec<i64> = (0..group.cands.len())
            .filter(|&i| chosen[i])
            .map(|i| group.number(i))
            .collect();
        let mut other: Vec<i64> = (0..back.cands.len())
            .filter(|&i| reversed[i])
            .map(|i| back.number(i))
            .collect();
        one.sort_unstable();
        other.sort_unstable();
        prop_assert_eq!(one, other);

        // and what settle makes of them too
        let mut one: Vec<i64> = (0..group.cands.len())
            .filter(|&i| settled[i])
            .map(|i| group.number(i))
            .collect();
        let mut other: Vec<i64> = (0..back.cands.len())
            .filter(|&i| back_settled[i])
            .map(|i| back.number(i))
            .collect();
        one.sort_unstable();
        other.sort_unstable();
        prop_assert_eq!(one, other);
    }
}
