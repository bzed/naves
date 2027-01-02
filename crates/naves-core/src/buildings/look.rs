// SPDX-FileCopyrightText: 2027 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What our tags say of a model beside its category: the houses it goes with, where it may stand, in which climate, and
//! the one thing it is made for (design 2027-01-02, part 1), and which of these things a building of the map is.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use super::Site;
use super::read::Tags;
use crate::climate::Climate;

/// The houses that look alike and stand together well.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HouseSet {
    /// Wooden houses, bare or stained.
    Timber,
    /// Wooden houses in light paint.
    Painted,
    /// Houses under a red roof.
    RedRoof,
    /// Houses of brick and plaster.
    Masonry,
    /// Town houses with an orange cornice.
    TownA,
    /// Town houses on a base of dark stone.
    TownB,
    /// Plain town houses, many with a shop.
    TownC,
    /// Houses with a flat roof, for a dry country.
    TownD,
}

impl HouseSet {
    /// The name of the set as the tag file writes it.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Timber => "timber",
            Self::Painted => "painted",
            Self::RedRoof => "red_roof",
            Self::Masonry => "masonry",
            Self::TownA => "town_a",
            Self::TownB => "town_b",
            Self::TownC => "town_c",
            Self::TownD => "town_d",
        }
    }
}

/// A kind of place a model may stand in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaceKind {
    /// A town.
    Town,
    /// A village.
    Village,
    /// A farm or a hamlet.
    Farm,
    /// A forest.
    Forest,
    /// The mountains.
    Mountain,
    /// A camp site or a holiday camp.
    Camp,
    /// A works or an industrial estate.
    Industry,
}

/// The climate a model is made for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelClimate {
    /// A dry country.
    Dry,
    /// Every other one, a cold one too.
    Temperate,
}

impl ModelClimate {
    /// Whether a map of this climate has the models made for this one.
    #[must_use]
    pub fn suits(self, climate: Climate) -> bool {
        (self == Self::Dry) == (climate == Climate::Dry)
    }
}

/// The one thing a model is made for: it is taken for no other building, and never to fill a gap.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Purpose {
    /// A radio station.
    Radio,
    /// A petrol station.
    Fuel,
    /// A fire station.
    Fire,
    /// A police station.
    Police,
    /// A hospital or a clinic.
    Hospital,
    /// A quarry.
    Quarry,
    /// A mine.
    Mine,
    /// A cement works.
    Cement,
    /// A coal plant.
    Coal,
    /// A power station or a substation.
    Power,
    /// A railway station.
    Station,
}

/// What the tags of a building, or of an area that holds it, name of the things there are models for.
pub(super) fn named_by(tags: &Tags) -> BTreeSet<Purpose> {
    use Purpose as P;
    let value = |key: &str| tags.get(key).map_or("", String::as_str);
    let any_of = |keys: &[&str], values: &[&str]| {
        keys.iter().any(|key| {
            value(key)
                .split(';')
                .any(|one| values.contains(&one.trim()))
        })
    };
    let yes = |key: &str| matches!(value(key), "yes" | "fm" | "am" | "dab");
    let mut found = BTreeSet::new();
    let mut add = |is: bool, purpose: Purpose| {
        if is {
            found.insert(purpose);
        }
    };
    add(
        value("man_made") == "communications_tower"
            || value("amenity") == "studio"
            || any_of(&["studio"], &["radio", "television"])
            || yes("communication:radio")
            || yes("communication:television"),
        P::Radio,
    );
    add(value("amenity") == "fuel", P::Fuel);
    add(any_of(&["amenity", "building"], &["fire_station"]), P::Fire);
    add(any_of(&["amenity", "building"], &["police"]), P::Police);
    add(
        any_of(
            &["amenity", "building", "healthcare"],
            &["hospital", "clinic"],
        ),
        P::Hospital,
    );
    add(any_of(&["landuse", "industrial"], &["quarry"]), P::Quarry);
    add(
        any_of(&["man_made"], &["mineshaft", "adit"])
            || any_of(&["industrial", "historic"], &["mine"]),
        P::Mine,
    );
    add(
        any_of(
            &["product", "industrial", "works"],
            &["cement", "concrete", "concrete_plant", "cement_plant"],
        ),
        P::Cement,
    );
    add(
        any_of(
            &["product", "industrial", "resource", "plant:source"],
            &["coal", "coke"],
        ),
        P::Coal,
    );
    // the panels on a roof make no power station of a house, nor does a field of them
    let of_the_sun = any_of(&["generator:source", "plant:source"], &["solar", "wind"]);
    add(
        (any_of(&["power"], &["plant", "substation"])
            || any_of(&["industrial"], &["power", "power_plant"]))
            && !of_the_sun,
        P::Power,
    );
    add(
        any_of(
            &["railway", "disused:railway", "abandoned:railway"],
            &["station", "halt"],
        ) || any_of(&["building"], &["train_station", "station"])
            || value("historic") == "railway_station",
        P::Station,
    );
    found
}

/// What `site` is of the things there are models for: by its own tags, those of what is inside it, and those of the
/// areas that hold it.
#[must_use]
pub fn purposes(site: &Site) -> BTreeSet<Purpose> {
    let mut found = named_by(&site.tags);
    for tags in &site.inside {
        found.extend(named_by(tags));
    }
    found.extend(&site.setting.purposes);
    found
}
