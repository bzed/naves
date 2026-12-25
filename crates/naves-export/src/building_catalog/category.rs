// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Category, style and storeys of a model that has no tag.

use naves_core::buildings::{Category, Style};

use super::filter::words;

/// A house this large is a block of flats.
const APARTMENT_AREA_M2: f64 = 250.0;
/// A house this high is a block of flats.
const APARTMENT_STOREYS: u8 = 4;
/// The roof and the plinth, and the height of a storey.
const ROOF_M: f64 = 1.5;
const STOREY_M: f64 = 2.9;

/// What the words of a name or folder say, the first that fits.
const BY_WORD: [(&str, Category); 24] = [
    ("church", Category::Church),
    ("chapel", Category::Chapel),
    ("barn", Category::Barn),
    ("cowshed", Category::Stable),
    ("stable", Category::Stable),
    ("greenhouse", Category::Greenhouse),
    ("garage", Category::Garage),
    ("shed", Category::Shed),
    ("hut", Category::Hut),
    ("school", Category::School),
    ("hospital", Category::Hospital),
    ("health", Category::Hospital),
    ("healthcare", Category::Hospital),
    ("police", Category::Police),
    ("policestation", Category::Police),
    ("firestation", Category::FireStation),
    ("hotel", Category::Hotel),
    ("shop", Category::Shop),
    ("store", Category::Shop),
    ("market", Category::Shop),
    ("pub", Category::Shop),
    ("office", Category::Office),
    ("warehouse", Category::Warehouse),
    ("workshop", Category::Workshop),
];

/// Parts of a plant and masts, by the start of a word of the name: they stand in the folders of buildings.
const PLANT_PARTS: [&str; 8] = [
    "convey",
    "crane",
    "heap",
    "hopper",
    "silo",
    "smokestack",
    "tower",
    "watertower",
];

/// Whether the model is no building that a building of the map could become: military, or a part of a plant.
fn is_apart(folder: &str, file: &str) -> bool {
    words(folder).any(|word| matches!(word, "military" | "dams"))
        || words(file).any(|word| PLANT_PARTS.iter().any(|part| word.starts_with(part)))
}

/// Whether `word` is `key` or its plural. The game numbers its cowsheds with letters (`farm_cowsheda`).
fn is(word: &str, key: &str) -> bool {
    if key == "cowshed" {
        return word.starts_with(key);
    }
    word.strip_prefix(key)
        .is_some_and(|rest| matches!(rest, "" | "s" | "es"))
}

fn by_words(text: &str) -> Option<Category> {
    let has = |key: &str| words(text).any(|word| is(word, key));
    BY_WORD
        .iter()
        .find(|(key, _)| has(key))
        .map(|(_, category)| *category)
        .or_else(|| has("industrial").then_some(Category::Industrial))
        .or_else(|| (has("rail") && has("station")).then_some(Category::Station))
}

/// The category of the model at `path` (lower case, `\`). `map` is its property of that name, `area` that of its
/// outline.
///
/// The property is a kind of map symbol: `house` stands on barracks, pipes and castle walls alike and says nothing,
/// so only the unambiguous values count.
pub(super) fn category(path: &str, map: Option<&str>, area: f64, storeys: u8) -> Category {
    match map
        .map(|value| value.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("church") => return Category::Church,
        Some("chapel") => return Category::Chapel,
        Some("hospital") => return Category::Hospital,
        Some("busstop") => return Category::Special,
        _ => {}
    }
    let (folder, file) = path.rsplit_once('\\').unwrap_or(("", path));
    if is_apart(folder, file) {
        return Category::Special;
    }
    if words(file).any(|word| word == "houseblock") {
        // blank gables on both sides; one for a corner has them on two sides that meet
        return if words(file).any(|word| word == "corner") {
            Category::Special
        } else {
            Category::RowHouse
        };
    }
    if let Some(found) = by_words(file).or_else(|| by_words(folder)) {
        return found;
    }
    if format!(r"{folder}\").contains(r"\residential\houses\") {
        return if area > APARTMENT_AREA_M2 || storeys >= APARTMENT_STOREYS {
            Category::Apartment
        } else {
            Category::House
        };
    }
    Category::Special
}

/// Where a model looks at home: by its path, else by its loot usages.
pub(super) fn style(path: &str, usage: &[String]) -> Style {
    let has = |key: &str| words(path).any(|word| is(word, key));
    if has("city") || has("town") || has("houseblock") {
        return Style::City;
    }
    if has("village") {
        return Style::Village;
    }
    if has("farm") {
        return Style::Rural;
    }
    let used = |name: &str| usage.iter().any(|u| u.eq_ignore_ascii_case(name));
    match (used("Town"), used("Village"), used("Farm")) {
        (true, false, _) => Style::City,
        (false, true, _) => Style::Village,
        (false, false, true) => Style::Rural,
        _ => Style::Any,
    }
}

/// The storeys that the name of a house tells. The number of `house_<N><letter>` counts the storeys (`house_2w03`
/// has 2); that of `houseblock_<N>f` counts the floors above the ground floor (`houseblock_3f1` has 4). N is 1 to 9.
fn storeys_in_name(stem: &str) -> Option<u8> {
    let (rest, block) = match stem.strip_prefix("house_") {
        Some(rest) => (rest, false),
        None => (stem.strip_prefix("houseblock_")?, true),
    };
    let mut chars = rest.chars();
    let digit = chars.next()?.to_digit(10).filter(|digit| *digit > 0)?;
    let letter = chars.next()?;
    let fits = if block {
        letter == 'f'
    } else {
        letter.is_ascii_alphabetic()
    };
    fits.then_some(())?;
    u8::try_from(digit + u32::from(block)).ok()
}

/// Whether the height of such a building says nothing about its storeys: it is one high room, or has a tower.
pub(super) fn is_hall(category: Category) -> bool {
    matches!(
        category,
        Category::Church
            | Category::Chapel
            | Category::Barn
            | Category::Stable
            | Category::Greenhouse
            | Category::Workshop
            | Category::Warehouse
            | Category::Industrial
            | Category::Garage
            | Category::Shed
            | Category::Hut
    )
}

/// The number of storeys of the model with this file name: that in the name of a house, else
/// `round((height - 1.5) / 2.9)`, at least 1.
pub(super) fn storeys(stem: &str, height: f64) -> u8 {
    if let Some(storeys) = storeys_in_name(stem) {
        return storeys;
    }
    let storeys = (height - ROOF_M) / STOREY_M;
    (2..=u8::MAX)
        .take_while(|n| f64::from(*n) - 0.5 <= storeys)
        .last()
        .unwrap_or(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(path: &str) -> Category {
        category(path, None, 80.0, 1)
    }

    #[test]
    fn the_property_counts_before_the_name() {
        let path = r"dz\structures\specific\churches\church1.p3d";
        assert_eq!(category(path, Some("chapel"), 80.0, 1), Category::Chapel);
        assert_eq!(category(path, Some("busstop"), 80.0, 1), Category::Special);
        assert_eq!(category(path, Some("house"), 80.0, 1), Category::Church);
    }

    #[test]
    fn the_name_counts_before_the_folder() {
        for (path, expected) in [
            (r"a\churches\chapel.p3d", Category::Chapel),
            (r"a\industrial\sheds\shed_open2.p3d", Category::Shed),
            (r"a\industrial\farms\cowshed_a.p3d", Category::Stable),
            (r"a\industrial\farms\farm_cowsheda.p3d", Category::Stable),
            (r"a\industrial\farms\barn_metal.p3d", Category::Barn),
            (
                r"a\industrial\mines\mine_building.p3d",
                Category::Industrial,
            ),
            (r"a\residential\stores\village_pub.p3d", Category::Shop),
            (r"a\residential\offices\x.p3d", Category::Office),
            (r"a\residential\misc\public_toilet.p3d", Category::Special),
            (r"a\rail\rail_station.p3d", Category::Station),
            (
                r"a\residential\bus\busstation_building.p3d",
                Category::Special,
            ),
        ] {
            assert_eq!(of(path), expected, "{path}");
        }
    }

    #[test]
    fn a_military_building_is_special_whatever_its_name() {
        for path in [
            r"a\military\tisy\tisy_garages2.p3d",
            r"a\military\houses\mil_barracks1.p3d",
        ] {
            assert_eq!(of(path), Category::Special, "{path}");
        }
    }

    #[test]
    fn a_plant_part_in_an_industrial_folder_is_no_building() {
        for path in [
            r"a\industrial\cementworks\cementworks_conveyor_up1.p3d",
            r"a\industrial\cementworks\cementworks_silobig1a.p3d",
            r"a\industrial\dams\dam_stone_40.p3d",
            r"a\industrial\farms\farm_watertower_small.p3d",
            r"a\industrial\mines\mine_conveyer1_10.p3d",
            r"a\industrial\power\power_vhv_tower.p3d",
            r"a\industrial\smokestacks\smokestack_big.p3d",
        ] {
            assert_eq!(of(path), Category::Special, "{path}");
        }
        let path = r"a\industrial\houses\factory_damaged.p3d";
        assert_eq!(of(path), Category::Industrial);
    }

    #[test]
    fn house_blocks_are_row_houses_but_not_at_a_corner() {
        let folder = r"a\residential\houseblocks";
        for (file, expected) in [
            ("houseblock_2f1", Category::RowHouse),
            ("houseblock_5f", Category::RowHouse),
            ("houseblock_1f_corner", Category::Special),
            ("houseblock_3f_corner2", Category::Special),
        ] {
            let path = format!(r"{folder}\{file}.p3d");
            assert_eq!(category(&path, Some("house"), 300.0, 4), expected, "{path}");
            assert_eq!(style(&path, &[]), Style::City, "{path}");
        }
    }

    #[test]
    fn large_or_high_houses_are_apartments() {
        let path = r"a\residential\houses\house_1.p3d";
        assert_eq!(category(path, None, 250.0, 3), Category::House);
        assert_eq!(category(path, None, 251.0, 1), Category::Apartment);
        assert_eq!(category(path, None, 80.0, 4), Category::Apartment);
    }

    #[test]
    fn storeys_are_rounded_and_at_least_one() {
        for (height, expected) in [(2.0, 1), (5.8, 1), (5.9, 2), (10.2, 3), (1e9, 255)] {
            assert_eq!(storeys("office", height), expected, "{height}");
        }
    }

    #[test]
    fn a_hall_has_one_storey_however_high_it_is() {
        for category in [
            Category::Church,
            Category::Barn,
            Category::Warehouse,
            Category::Industrial,
            Category::Shed,
        ] {
            assert!(is_hall(category), "{category:?}");
        }
        for category in [Category::House, Category::Office, Category::Special] {
            assert!(!is_hall(category), "{category:?}");
        }
    }

    #[test]
    fn the_name_of_a_house_counts_before_its_height() {
        for (stem, expected) in [
            ("house_1w01", 1),
            ("house_2w03_brown", 2),
            ("houseblock_3f_corner1", 4),
            ("houseblock_1f1", 2),
            ("houseblock_5f", 6),
            ("houseblock_2b", 3),
            ("house_0w1", 3),
            ("house_2", 3),
            ("house_22w", 3),
            ("greenhouse_2w", 3),
            ("shed_2w", 3),
        ] {
            assert_eq!(storeys(stem, 10.2), expected, "{stem}");
        }
    }

    #[test]
    fn the_style_follows_the_name_then_the_usage() {
        let usage = |names: &[&str]| names.iter().map(ToString::to_string).collect::<Vec<_>>();
        assert_eq!(style(r"a\city_hall.p3d", &usage(&["Village"])), Style::City);
        assert_eq!(style(r"a\x.p3d", &usage(&["Village"])), Style::Village);
        assert_eq!(style(r"a\x.p3d", &usage(&["Farm"])), Style::Rural);
        assert_eq!(style(r"a\x.p3d", &usage(&["Town", "Village"])), Style::Any);
    }
}
