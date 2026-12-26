// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The dwarf-pine belt's own plants (plant models design 5.6).

#![expect(
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    reason = "test code and helpers; failing loudly is the point, the numbers are tiny"
)]

use std::collections::BTreeMap;

use naves_core::climate::Climate;
use naves_core::heightmap::Heightmap;
use naves_core::objects::GeneratedObject;
use naves_core::project::{FillForm, FillSetting, Project};
use naves_core::surround::Surroundings;
use naves_core::vegetation::bands::{Wander, effective_height_m};
use naves_core::vegetation::belt::{BeltPlants, flat_share, plants_per_ha, split_belt};
use naves_core::vegetation::fills::{place_fills, share_at, vegetation_fills};
use naves_core::vegetation::tags::{Kind, TreeTags, Variant};
use naves_formats::osm::OsmData;

#[path = "common/veg.rs"]
mod veg;

use veg::{Veg, flat_sized, mugo, project};

const FLAT: &str = "naves\\plants\\pinus_mugo\\b_pinusmugo_flat.p3d";
const FULL: &str = "naves\\plants\\pinus_mugo\\b_pinusmugo_full.p3d";

/// The two models of the belt and one plant of the game, with their crown radii.
fn library() -> (BTreeMap<String, TreeTags>, BTreeMap<String, f64>) {
    let game = TreeTags {
        species: "piceaabies".to_owned(),
        belt: false,
        ..mugo(1)
    };
    let tags = [
        (FLAT.to_owned(), mugo(1)),
        (FULL.to_owned(), mugo(2)),
        ("game.p3d".to_owned(), game),
    ]
    .into();
    let crowns = [(FLAT.to_owned(), 1.5), (FULL.to_owned(), 1.8)].into();
    (tags, crowns)
}

#[test]
fn the_marked_models_are_taken_out_of_the_tags() {
    let (mut tags, crowns) = library();
    // a marked model that is no plant of the belt is taken out as well
    tags.insert(
        "other.p3d".to_owned(),
        TreeTags {
            species: "pinuscembra".to_owned(),
            climate: vec![Climate::Cold],
            ..mugo(1)
        },
    );
    let (automatic, plants) = split_belt(&tags, &crowns, Climate::Temperate);
    assert_eq!(automatic.keys().collect::<Vec<_>>(), ["game.p3d"]);
    assert_eq!(
        plants,
        Some(BeltPlants {
            flat: FLAT.to_owned(),
            full: FULL.to_owned(),
            flat_radius_m: 1.5,
            full_radius_m: 1.8,
        })
    );
}

#[test]
fn one_of_the_two_alone_is_no_belt_plant() {
    for gone in [FLAT, FULL] {
        let (mut tags, crowns) = library();
        tags.remove(gone);
        let (automatic, plants) = split_belt(&tags, &crowns, Climate::Temperate);
        assert_eq!(plants, None, "without {gone}");
        assert_eq!(automatic.keys().collect::<Vec<_>>(), ["game.p3d"]);
    }
    // an entry of the project's tag file that replaces one of the two, without the mark, is a plant like any other
    let (mut tags, crowns) = library();
    tags.get_mut(FULL).unwrap().belt = false;
    let (automatic, plants) = split_belt(&tags, &crowns, Climate::Temperate);
    assert_eq!(plants, None);
    assert!(automatic.contains_key(FULL));
    // and two of another climate, species or kind are none either
    let (tags, crowns) = library();
    assert_eq!(split_belt(&tags, &crowns, Climate::Cold).1, None);
    for change in [
        (|t: &mut TreeTags| t.species = "pinuscembra".to_owned()) as fn(&mut TreeTags),
        |t| t.kind = Kind::Tree,
    ] {
        let (mut tags, crowns) = library();
        change(tags.get_mut(FLAT).unwrap());
        assert_eq!(split_belt(&tags, &crowns, Climate::Temperate).1, None);
    }
}

#[test]
fn a_variant_is_no_belt_plant() {
    for model in [FLAT, FULL] {
        let (mut tags, crowns) = library();
        tags.get_mut(model).unwrap().variant = Some(Variant::Winter);
        let (automatic, plants) = split_belt(&tags, &crowns, Climate::Temperate);
        assert_eq!(plants, None, "{model}");
        // it is marked all the same, so the automatic choice does not get it
        assert!(!automatic.contains_key(model));
    }
}

#[test]
fn of_two_marked_models_of_a_size_the_first_by_name_is_taken() {
    let (mut tags, mut crowns) = library();
    // one sorts before the library's flat model, one after its full-grown one
    for (model, size, radius) in [("a_flat.p3d", 1, 1.1), ("z_full.p3d", 2, 2.2)] {
        tags.insert(model.to_owned(), mugo(size));
        crowns.insert(model.to_owned(), radius);
    }
    let plants = split_belt(&tags, &crowns, Climate::Temperate).1.unwrap();
    assert_eq!(
        (plants.flat.as_str(), plants.flat_radius_m),
        ("a_flat.p3d", 1.1)
    );
    assert_eq!((plants.full.as_str(), plants.full_radius_m), (FULL, 1.8));
}

#[test]
fn a_radius_that_is_no_number_is_no_belt_plant() {
    for radius in [
        None,
        Some(f64::NAN),
        Some(f64::INFINITY),
        Some(0.0),
        Some(-1.0),
    ] {
        for model in [FLAT, FULL] {
            let (tags, mut crowns) = library();
            match radius {
                Some(r) => crowns.insert(model.to_owned(), r),
                None => crowns.remove(model),
            };
            let plants = split_belt(&tags, &crowns, Climate::Temperate).1;
            assert_eq!(plants, None, "{model} with {radius:?}");
        }
    }
}

/// A map of forest near the tree line, where trees are scaled down, with a `[[fill]]` of the forest that names one
/// spruce; with `marked`, that model carries the mark of the belt.
fn named_forest(marked: bool) -> Vec<GeneratedObject> {
    const MODEL: &str = "dz\\plants\\tree\\t_piceaabies_1f.p3d";
    let mut p = project();
    p.fills.push(FillSetting {
        id: "forest".to_owned(),
        form: FillForm::Tree,
        spacing_m: 4.5,
        density_per_ha: 250.0,
        max_slope_deg: 45.0,
        half_density_from_deg: 35.0,
        scale: (1.0, 1.0),
        tilt_deg: 0.0,
        models: [(MODEL.to_owned(), 1.0)].into_iter().collect(),
    });
    let hm = Heightmap {
        h: vec![1850.0; 256 * 256],
        ..flat_sized(1000.0)
    };
    let mut v = Veg::new(
        p,
        Some(&|_, _| 10),
        OsmData::default(),
        Surroundings::default(),
        hm,
    );
    if marked {
        v.named_tags.get_mut(MODEL).unwrap().belt = true;
        let (automatic, plants) = split_belt(&v.named_tags, &v.crowns, v.p.climate);
        v.tags = automatic;
        v.belt_plants = plants;
        assert!(!v.tags.contains_key(MODEL));
    }
    v.run(200.0, 200.0, 500.0, 500.0)
        .into_iter()
        .filter(|o| o.model == MODEL)
        .collect()
}

#[test]
fn a_fill_that_names_a_marked_model_still_treats_it_as_what_it_is() {
    let unmarked = named_forest(false);
    // the tree line makes these trees smaller: only a model that is known as a tree gets that
    assert!(
        unmarked.iter().any(|o| o.scale < 0.99),
        "{}",
        unmarked.len()
    );
    assert_eq!(named_forest(true), unmarked);
}

// ---- the numbers of the belt ----

#[test]
fn the_flat_share_rises_from_a_quarter_to_seven_tenths_of_the_belt() {
    for (t, want) in [
        (0.0, 0.0),
        (0.25, 0.0),
        (0.475, 0.5),
        (0.70, 1.0),
        (1.0, 1.0),
        (f64::NAN, 0.0),
    ] {
        assert!(
            (flat_share(t) - want).abs() < 1e-9,
            "{t}: {}",
            flat_share(t)
        );
    }
}

#[test]
fn the_plants_per_hectare_follow_the_crown_area() {
    let scale = (0.85, 1.15);
    assert!((plants_per_ha(1.1, 1.5, scale) - 1544.6).abs() < 1.0);
    // nothing sensible to plant: none
    for (cover, radius, scale) in [
        (f64::NAN, 1.5, scale),
        (1.0, 0.0, scale),
        (1.0, 1.5, (0.0, 0.0)),
        (1.0, f64::INFINITY, scale),
    ] {
        assert!(plants_per_ha(cover, radius, scale).abs() < 1e-9);
    }
}

// ---- planting them ----

/// The belt of the default bands reaches from 2000 to 2300 m: only full-grown plants up to this height ...
const FULL_TO_M: f64 = 2075.0;
/// ... and only flat ones from this one.
const FLAT_FROM_M: f64 = 2210.0;
/// The single trees of the band below stand up to this height.
const KAMPF_TO_M: f64 = 2100.0;

/// Ground of 1000 m at `base` m real, rising by `rise` m per metre to the north, all of the class `code`.
fn ground(p: Project, base: f32, rise: f32, code: u8) -> Veg {
    let mut hm = flat_sized(1000.0);
    let cell = hm.cell_m;
    for (i, h) in hm.h.iter_mut().enumerate() {
        *h = base + rise * cell * (i / 256) as f32;
    }
    Veg::new(
        p,
        Some(&move |_, _| code),
        OsmData::default(),
        Surroundings::default(),
        hm,
    )
}

/// [`ground`] of forest with the two plants of the belt.
fn belt(base: f32, rise: f32) -> Veg {
    ground(project(), base, rise, 10).with_belt_plants(FLAT, FULL)
}

fn whole(v: &Veg) -> Vec<GeneratedObject> {
    v.run(0.0, 0.0, 999.0, 999.0)
}

fn eff(v: &Veg, at: (f64, f64)) -> f64 {
    effective_height_m(&v.hm, &v.p.scale, at, Wander::of(&v.p))
}

fn is_mugo(o: &GeneratedObject) -> bool {
    o.model == FLAT || o.model == FULL
}

fn in_belt_fill(o: &GeneratedObject) -> bool {
    o.id.feature.starts_with("dwarf_pine")
}

/// The effective height of every *mugo* of `v` and whether it is a flat one.
fn heights(v: &Veg) -> Vec<(f64, bool)> {
    whole(v)
        .iter()
        .filter(|o| is_mugo(o))
        .map(|o| (eff(v, (o.x, o.y)), o.model == FLAT))
        .collect()
}

#[test]
fn the_bottom_of_the_belt_is_full_grown_and_the_top_flat() {
    let plants: Vec<_> = [2050.0, 2260.0]
        .into_iter()
        .flat_map(|h| heights(&belt(h, 0.0)))
        .collect();
    let bottom: Vec<_> = plants.iter().filter(|(e, _)| *e < FULL_TO_M).collect();
    let top: Vec<_> = plants.iter().filter(|(e, _)| *e >= FLAT_FROM_M).collect();
    assert!(bottom.len() > 1000 && top.len() > 1000);
    assert!(bottom.iter().all(|(_, flat)| !flat));
    assert!(top.iter().all(|(_, flat)| *flat));
}

#[test]
fn the_middle_mixes_them() {
    // 0.45 to 0.50 of the belt's height
    let middle: Vec<_> = heights(&belt(2142.0, 0.0))
        .into_iter()
        .filter(|(e, _)| (2135.0..2150.0).contains(e))
        .collect();
    assert!(middle.len() > 500, "{} plants", middle.len());
    let share = middle.iter().filter(|(_, flat)| *flat).count() as f64 / middle.len() as f64;
    assert!(
        (0.4..=0.6).contains(&share),
        "flat share {share:.3} of {} plants",
        middle.len()
    );
}

#[test]
fn the_belts_plants_stand_in_the_belt_only() {
    // 1800 to 2600 m: forest, belt and bare ground
    let v = belt(1800.0, 0.8);
    let plants = heights(&v);
    assert!(plants.len() > 1000, "{} plants", plants.len());
    // (the bands mix over 50 m to either side)
    assert!(plants.iter().all(|(e, _)| (1950.0..2350.0).contains(e)));
}

/// The crown area of the *mugo* of the fill `preset` of `v` at effective heights in `range`, over the area that the
/// design asks for: `cover` times the ground of the fill times the factor of its places. `density` is the density of
/// the full-grown plants against that of the flat ones where only full-grown ones stand, else 1.
fn cover_ratio(
    v: &Veg,
    objects: &[GeneratedObject],
    preset: &str,
    range: std::ops::Range<f64>,
    cover: f64,
    density: f64,
) -> f64 {
    let crowns: f64 = objects
        .iter()
        .filter(|o| is_mugo(o) && o.id.feature.starts_with(preset))
        .filter(|o| range.contains(&eff(v, (o.x, o.y))))
        .map(|o| std::f64::consts::PI * veg::crown_of(v, o).powi(2))
        .sum();
    let input = v.input();
    let ground: f64 = (0..500 * 500)
        .map(|i| {
            (
                2.0 * f64::from(i % 500) + 1.0,
                2.0 * f64::from(i / 500) + 1.0,
            )
        })
        .filter(|at| range.contains(&eff(v, *at)))
        .map(|at| 4.0 * share_at(&input, preset, at) / density)
        .sum();
    assert!(ground > 20_000.0, "{ground} m2 of {preset}");
    crowns / (ground * cover)
}

#[test]
fn the_crown_cover_is_as_designed() {
    // where only full-grown plants stand there are fewer of them, by the areas of the crowns; and 4 % of the plants
    // there are the small trees of the Kampfzone (from 2050 m, where no tree of the forest stands in their way)
    let fewer = (1.5_f64 / 1.75).powi(2);
    for (name, base, range, density, trees) in [
        ("flat", 2260.0, FLAT_FROM_M..2400.0, 1.0, 0.0),
        ("full-grown", 2060.0, 2050.0..FULL_TO_M, fewer, 0.04),
    ] {
        let v = belt(base, 0.0);
        let objects = whole(&v);
        for (preset, cover) in [("dwarf_pine/thicket", 1.1), ("dwarf_pine/patch", 1.0)] {
            let cover = cover * (1.0 - trees);
            let got = cover_ratio(&v, &objects, preset, range.clone(), cover, density);
            assert!(
                (0.9..=1.1).contains(&got),
                "{name} {preset}: cover {:.3}, asked {cover:.3}",
                got * cover
            );
        }
        // the patches: 0.5 to 1.0 by their place, less towards their edges, and never more than that
        let input = v.input();
        let shares: Vec<f64> = (0..1000)
            .map(|i| (f64::from(i) + 0.5, 500.0))
            .filter(|at| range.contains(&eff(&v, *at)))
            .map(|at| share_at(&input, "dwarf_pine/patch", at) / density)
            .filter(|s| *s > 0.0)
            .collect();
        assert!(shares.iter().all(|s| (0.1 - 1e-9..=1.0 + 1e-9).contains(s)));
    }
}

#[test]
fn the_belt_has_no_stand_ins() {
    for (code, fill) in [(10, "dwarf_pine"), (20, "scrub")] {
        let v = ground(project(), 1950.0, 0.4, code).with_belt_plants(FLAT, FULL);
        let objects = whole(&v);
        // (up to 2050 m a place may belong to the band of the trees, whose scrub has bushes of its own)
        let plants: Vec<_> = objects
            .iter()
            .filter(|o| o.id.feature.starts_with(fill))
            .filter(|o| fill == "dwarf_pine" || eff(&v, (o.x, o.y)) >= 2050.0)
            .collect();
        assert!(plants.iter().filter(|o| is_mugo(o)).count() > 1000);
        for o in plants.iter().filter(|o| !is_mugo(o)) {
            // what is left are the single small trees of the Kampfzone, and scrub has none of them
            assert_eq!(fill, "dwarf_pine", "{} in scrub", o.model);
            assert_eq!(v.tag(o).kind, Kind::Tree, "{}", o.model);
            assert!(eff(&v, (o.x, o.y)) < KAMPF_TO_M, "{}", o.model);
        }
    }
}

/// The scales of the *mugo* of the patches and thickets of `v`.
fn scales(v: &Veg) -> Vec<f64> {
    whole(v)
        .iter()
        .filter(|o| is_mugo(o) && in_belt_fill(o))
        .map(|o| o.scale)
        .collect()
}

/// `scales` fill the range from `low` to `high`.
fn assert_scales(scales: &[f64], low: f64, high: f64) {
    let least = scales.iter().copied().fold(f64::INFINITY, f64::min);
    let most = scales.iter().copied().fold(0.0, f64::max);
    let near = 0.02 * (high - low);
    assert!(scales.len() > 100, "{} plants", scales.len());
    assert!((low - 1e-9..low + near).contains(&least), "{least}");
    assert!((high - near..high + 1e-9).contains(&most), "{most}");
}

#[test]
fn the_scales_are_0_85_to_1_15() {
    assert_scales(&scales(&belt(2150.0, 0.0)), 0.85, 1.15);
}

/// The belt at 2260 m with a `[[fill]]` of the belt that names no model.
fn belt_with_fill(scale: (f64, f64), density_per_ha: f64) -> Veg {
    let mut p = project();
    p.fills.push(FillSetting {
        id: "dwarf_pine".to_owned(),
        form: FillForm::Bush,
        spacing_m: 2.5,
        density_per_ha,
        max_slope_deg: 45.0,
        half_density_from_deg: 35.0,
        scale,
        tilt_deg: 8.0,
        models: BTreeMap::new(),
    });
    ground(p, 2260.0, 0.0, 10).with_belt_plants(FLAT, FULL)
}

#[test]
fn a_fill_scale_scales_the_mugo() {
    let v = belt_with_fill((1.8, 2.2), 400.0);
    assert_scales(&scales(&v), 1.70, 2.30);
    // larger plants, fewer of them: the cover stays
    let range = FLAT_FROM_M..2400.0;
    for (preset, cover) in [("dwarf_pine/thicket", 1.1), ("dwarf_pine/patch", 1.0)] {
        let got = cover_ratio(&v, &whole(&v), preset, range.clone(), cover, 1.0);
        assert!((0.9..=1.1).contains(&got), "{preset}: {got}");
    }
}

#[test]
fn a_fill_density_changes_the_number_in_proportion() {
    let v = belt_with_fill((0.9, 1.1), 200.0);
    let range = FLAT_FROM_M..2400.0;
    for (preset, cover) in [("dwarf_pine/thicket", 1.1), ("dwarf_pine/patch", 1.0)] {
        let got = cover_ratio(&v, &whole(&v), preset, range.clone(), cover, 1.0);
        assert!((0.45..=0.55).contains(&got), "{preset}: {got}");
    }
    // a fill of density 0 plants none
    assert!(!whole(&belt_with_fill((0.9, 1.1), 0.0)).iter().any(is_mugo));
}

/// The number of *mugo* in the thickets and in the patches of `v`.
fn counts(v: &Veg) -> [f64; 2] {
    let objects = whole(v);
    ["dwarf_pine/thicket", "dwarf_pine/patch"].map(|preset| {
        objects
            .iter()
            .filter(|o| is_mugo(o) && o.id.feature.starts_with(preset))
            .count() as f64
    })
}

/// The belt at 2260 m at the project's `density`, with a `[[fill]]` of `per_ha` plants per hectare if there is one.
fn belt_of_density(density: f64, per_ha: Option<f64>) -> Veg {
    let mut v = match per_ha {
        Some(per_ha) => belt_with_fill((0.9, 1.1), per_ha),
        None => belt(2260.0, 0.0),
    };
    v.p.vegetation.density = density;
    v
}

#[test]
fn the_density_of_the_project_multiplies_the_plants_of_the_belt() {
    let one = counts(&belt_of_density(1.0, None));
    // 0 to 4 are the settings a project can have. At 4 a thicket asks for 6180 plants per hectare, 0.89 m apart: the
    // least spacing of a fill, 0.5 m, is not reached, so all of them stand
    for (density, per_ha, times) in [
        (0.5, None, 0.5),
        (2.0, None, 2.0),
        (4.0, None, 4.0),
        // the density of a fill multiplies with it
        (2.0, Some(800.0), 4.0),
        (0.5, Some(800.0), 1.0),
    ] {
        let got = counts(&belt_of_density(density, per_ha));
        for (fill, (got, one)) in ["thicket", "patch"].iter().zip(got.iter().zip(one)) {
            let ratio = got / one;
            assert!(
                (0.9 * times..=1.1 * times).contains(&ratio),
                "{fill} at {density} and {per_ha:?}: {ratio:.3} times the plants, asked {times}"
            );
        }
    }
}

#[test]
fn a_density_up_to_1_only_thins_the_belt() {
    let spacings = |density: f64| {
        let v = belt_of_density(density, None);
        let presets = vegetation_fills(&v.input()).extra_presets;
        ["dwarf_pine/thicket", "dwarf_pine/patch"].map(|preset| presets[preset].clone())
    };
    assert_eq!(spacings(0.5), spacings(1.0));
    assert_eq!(spacings(0.0), spacings(1.0));
}

#[test]
fn the_kampfzone_trees_of_the_belt_keep_their_scale() {
    // 0.6 of a scale of 0.9 to 1.1, as without plants of its own, not of the 0.85 to 1.15 of the mugo
    let v = belt(2040.0, 0.0);
    let objects = whole(&v);
    for preset in ["dwarf_pine/thicket", "dwarf_pine/patch"] {
        let scales: Vec<f64> = objects
            .iter()
            .filter(|o| o.id.feature.starts_with(preset))
            .filter(|o| !is_mugo(o) && !o.model.contains("pinussylvestris"))
            .map(|o| o.scale)
            .collect();
        let least = scales.iter().copied().fold(f64::INFINITY, f64::min);
        let most = scales.iter().copied().fold(0.0, f64::max);
        assert!(scales.len() > 20, "{preset}: {} trees", scales.len());
        assert!(
            least >= 0.54 - 1e-9 && most <= 0.66 + 1e-9 && most - least > 0.08,
            "{preset}: {least} to {most}"
        );
    }
}

#[test]
fn the_kampfzone_pines_keep_the_range_of_their_scale() {
    // the plants of the patches roll their scale in a range of their own; a small Scots pine among them takes the
    // place of its roll over to `belt_pine_scale`, and none piles up at an end of that
    let mut p = project();
    p.vegetation.belt_pine_scale = (0.7, 0.8);
    let v = ground(p, 2040.0, 0.0, 10).with_belt_plants(FLAT, FULL);
    let pines: Vec<f64> = whole(&v)
        .iter()
        .filter(|o| o.id.feature.starts_with("dwarf_pine/patch"))
        .filter(|o| o.model.contains("pinussylvestris"))
        .map(|o| o.scale)
        .collect();
    assert!(pines.len() > 50, "{} pines", pines.len());
    for s in &pines {
        assert!((0.7 + 1e-9..0.8 - 1e-9).contains(s), "{s}");
    }
}

#[test]
fn the_belt_of_mugo_is_tile_local() {
    // at the middle of the belt, where both models stand, and in the Kampfzone
    for base in [2040.0, 2142.0] {
        let v = belt(base, 0.0);
        let in_tile = |objects: Vec<GeneratedObject>| -> Vec<GeneratedObject> {
            objects
                .into_iter()
                .filter(|o| o.id.feature.ends_with(":1:1"))
                .collect()
        };
        let alone = in_tile(v.run(256.0, 256.0, 511.0, 511.0));
        assert!(alone.iter().filter(|o| is_mugo(o)).count() > 300);
        assert_eq!(alone, in_tile(whole(&v)));
        // ground two tiles away changes nothing
        let mut far = belt(base, 0.0);
        for row in 200..256 {
            for col in 200..256 {
                far.hm.h[row * 256 + col] += 60.0;
            }
        }
        assert_eq!(alone, in_tile(far.run(256.0, 256.0, 511.0, 511.0)));
    }
}

/// The fills of the belt are drawn only in the tiles that can hold a plant of it: no *Pinus mugo* is lost by that.
#[test]
fn the_tiles_of_the_belt_leave_no_mugo_out() {
    // a slope from below the belt to above it, with some tiles that hold nothing of it
    let v = belt(1500.0, 1.0);
    let input = v.input();
    let fills = vegetation_fills(&input);
    let mut everywhere = vegetation_fills(&input);
    let mut skipped = 0;
    for area in &mut everywhere.areas {
        let tiles = area.tiles.take();
        if area.id.starts_with("dwarf_pine") {
            skipped += 16 - tiles.unwrap().len();
        }
    }
    assert!(skipped > 0, "the belt is in every tile");
    let limited = place_fills(&input, &fills, None);
    assert!(limited.iter().filter(|o| is_mugo(o)).count() > 1000);
    assert_eq!(limited, place_fills(&input, &everywhere, None));
}

#[test]
fn two_runs_are_the_same() {
    let first = whole(&belt(2142.0, 0.0));
    assert!(first.iter().any(is_mugo));
    assert_eq!(first, whole(&belt(2142.0, 0.0)));
}
