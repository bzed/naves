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
use naves_core::project::{FillForm, FillSetting};
use naves_core::surround::Surroundings;
use naves_core::vegetation::belt::{BeltPlants, split_belt};
use naves_core::vegetation::tags::{Kind, Leaf, Stand, TreeTags, Variant};
use naves_formats::osm::OsmData;

#[path = "common/veg.rs"]
mod veg;

use veg::{Veg, flat_sized, project};

const FLAT: &str = "naves\\plants\\pinus_mugo\\b_pinusmugo_flat.p3d";
const FULL: &str = "naves\\plants\\pinus_mugo\\b_pinusmugo_full.p3d";

fn mugo(size: u8) -> TreeTags {
    TreeTags {
        species: "pinusmugo".to_owned(),
        leaf: Leaf::Needleleaved,
        kind: Kind::Bush,
        size,
        stand: Stand::Solitary,
        climate: vec![Climate::Temperate],
        variant: None,
        hedge: false,
        fruit: false,
        riparian: false,
        belt: true,
    }
}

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
