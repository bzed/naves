// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Which model of the game a building gets (design 6.5). Sizes are real ones, long side with long side.
//!
//! # A landmark takes the best model, but a school and a clinic not one that is far too large
//!
//! A landmark takes the best model of its category, whatever its size. A **school** and a **hospital** (a clinic) are
//! the exception: the models of the game are far larger than the buildings of the map, so a school of 300 m² would
//! take a model of 2542 m² and with it the room of the houses of its town. A landmark of one of those two categories
//! takes a model that covers at most [`LANDMARK_MOST`] times its real ground: the best of its own category under that
//! limit, else one of the categories near it, chosen by size as an ordinary building, and only when there is none
//! anywhere is it chosen as before. All other categories stay as they are: a fire station or a church that is too big
//! is still recognised for what it is.
//!
//! # From tags to a category
//!
//! [`category`] asks, in this order; a value that is not listed here says nothing and the next one is asked:
//!
//! 1. The building's own tags: `railway=station` or `halt`, then whether it is a castle or a palace (below), then
//!    `building`, `amenity`, `shop`, `tourism`, `office`, `craft`, `historic`, `man_made`. The generic
//!    `building=public`, `civic` and `commercial` say less than the others and count after `man_made`.
//! 2. What is inside it (`amenity`, `shop`, `tourism`, `office`, `craft`): first a monastery, school, hospital,
//!    town hall, fire station or hotel, then anything else. A place of worship inside makes no church.
//! 3. The land use around it.
//! 4. The group and the size.
//!
//! # Castles and palaces
//!
//! A building is one of them when its own tags say so: `building=castle` or `palace`, `historic=castle`, `manor`,
//! `palace`, `fort` or `tower_house`, or a `castle_type` (but `no`). Not so a church, chapel or cathedral (it stays
//! what it is), a station (`building=train_station`, `station`) or an outbuilding (`building=shed`, `garage`,
//! `garages`, `farm_auxiliary`, `barn`, `stable`, `sty` or `cowshed`), which also is no landmark for it. What else it
//! is used as, a school or a hotel, does not count: its look wins.
//!
//! | it has | category |
//! |---|---|
//! | a ruin (`building=ruins`, `historic=ruins`, `ruins=yes`), also of a palace | castle |
//! | `castle_type=stately`, `palace`, `manor` | palace |
//! | any other `castle_type` | castle |
//! | no `castle_type`: `historic=fort`, `tower_house` | castle |
//! | no `castle_type`: `building=castle`, `palace`, `historic=castle`, `manor`, `palace` | palace |
//!
//! A ruin without any of these tags, a church or a house too, gets no model ([`Category::Special`]), is no landmark
//! and does not count for the size of its group. [`read_sites`](super::read_sites) reads `building=ruins` only with
//! such a tag.
//!
//! A palace is not one model but several ([`palace`]); [`provisional`] gives none for it.
//!
//! | `building` | category |
//! |---|---|
//! | `church`, `cathedral`, `monastery` | church |
//! | `chapel` | chapel |
//! | `school`, `kindergarten`, `college`, `university` | school |
//! | `hospital`, `clinic` | hospital |
//! | `fire_station` / `police` | fire station / police |
//! | `townhall`, `government`, `office` | office |
//! | `public`, `civic`, `commercial` | office, if no other own tag says more |
//! | `retail`, `supermarket`, `shop`, `kiosk` | shop |
//! | `hotel` | hotel |
//! | `train_station`, `station` | station (no model: the ground is kept for the railway) |
//! | `industrial`, `manufacture` / `warehouse`, `hangar` / `workshop` | industrial / warehouse / workshop |
//! | `garage`, `garages` / `shed` / `hut`, `cabin` | garage / shed / hut |
//! | `greenhouse`, `glasshouse` / `barn` / `stable`, `sty` | greenhouse / barn / stable |
//! | `farm_auxiliary`, `cowshed` | stable from 150 m², else by size as on a farm |
//! | `house`, `semidetached_house` | house, or row house |
//! | `detached`, `bungalow`, `villa`, `farm`, `farmhouse` | house |
//! | `residential` | by size as in a village |
//! | `terrace` / `apartments`, `dormitory` | row house / apartment house |
//!
//! | other tag | category |
//! |---|---|
//! | `railway=station`, `halt` (own tags only) | station, whatever else it says: design 6.3 only keeps its ground |
//! | `amenity=place_of_worship` (own tags only) | chapel under 80 m², else church |
//! | `amenity=monastery` / `school`, `kindergarten`, `college`, `university` | church / school |
//! | `amenity=hospital`, `clinic` / `fire_station` / `police` | hospital / fire station / police |
//! | `amenity=townhall`, `courthouse`, `community_centre`, `bank`, `post_office`, `doctors`, `dentist` | office |
//! | `amenity=restaurant`, `pub`, `bar`, `cafe`, `fast_food`, `biergarten`, `ice_cream`, `pharmacy`, `marketplace`, `fuel` | shop |
//! | `shop=*` but `no` and `vacant` / `office=*` / `craft=*`, both but `no` and `vacant` | shop / office / workshop |
//! | `tourism=hotel`, `hostel`, `motel` / `guest_house`, `chalet` / `alpine_hut`, `wilderness_hut` | hotel / house / hut |
//! | `historic=church`, `monastery` / `chapel`, `wayside_chapel`, `wayside_shrine` | church / chapel |
//! | `man_made=works` | industrial |
//!
//! Land use: `farmyard` as on a farm; `industrial` a shed under 60 m², a workshop under 250 m², else industrial;
//! `commercial` offices and `retail` a shop, a shed under 40 m²; `residential` as in a village.
//!
//! Group and size: an outbuilding is a shed. On a farm the first building is a house, the others a shed under
//! 60 m², a workshop under 120 m², else a barn (never a stable by size). In a village or town it is a house up to
//! 250 m² and an apartment house above. Alone it is a hut under 40 m², a house up to 250 m², else a barn.
//! An outbuilding on a farm goes by the farm sizes.
//!
//! In a town a main building that touches another and would be a house, or by its size an apartment house, is a
//! row house.

use std::collections::BTreeMap;

use rstar::RTree;
use rstar::primitives::GeomWithData;

use super::group::OUTBUILDING_KINDS;
use super::look::named_by;
use super::read::{Tags, boxed, envelope};
use super::suit::{Suits, is_hall, is_of_a_works, no_higher};
use super::{
    BuildingModel, Category, Group, GroupKind, HouseSet, Landuse, PalaceSize, Purpose, Role, Site,
    Style, purposes,
};
use crate::climate::Climate;
use crate::fill::rng::hash_of;
use crate::flat::{Rect, push};
use crate::project::Scale;

/// Each side of a model that fits is between these parts of the building's.
const FIT: (f64, f64) = (0.7, 1.25);
/// On a slope a model is taken whose sides are down to this part of the building's ([`Suits::fall_m`]).
const LEAST_ON_A_SLOPE: f64 = 0.5;
/// What a metre of fall under a model takes off its score.
const FALL_COST: f64 = 1.0;
/// A house of the better set that does not fit is taken before one of the next set while its size is no more than this
/// further off ([`off`]) than that of the nearest house of any set. A house that does not fit varies among those.
const SET_BEFORE_SIZE: f64 = 0.4;
/// Scores closer than this are a tie.
const TIE: f64 = 1e-9;
/// How many of the nearest buildings done are looked at for [`vary`].
const NEAR: usize = 3;
/// How much a side of a model taken for variety may differ.
const VARY_SHARE: f64 = 0.1;
/// The most the outline of a model may cover of the real ground of a landmark of a category that is not built too
/// big, a school or a hospital, as a multiple of [`Site::area_m2`] (design 6.5 rule 3).
pub const LANDMARK_MOST: f64 = 2.0;
/// The most a model that stands in for a real building may be of its sides (Ruling 63, [`stand_ins`]).
pub const MOST_OF_REAL: f64 = 1.25;
/// And the least, unless it is a landmark.
pub const LEAST_OF_REAL: f64 = 0.5;
/// How much a side may be over or under those for rounding.
const SIDE_SLACK_M: f64 = 1e-9;
/// How much both sides of two models may differ for them to be of the same size.
const SAME_SIZE: f64 = 0.05;
/// Buildings closer than this, wall to wall in real metres, touch.
const TOUCH_M: f64 = 0.5;

/// A place of worship smaller than this is a chapel.
const CHAPEL_M2: f64 = 80.0;
/// On a farm: a shed under the first, a workshop under the second, else a barn.
const FARM_SHED_M2: f64 = 60.0;
const BARN_M2: f64 = 120.0;
/// A farm building (`farm_auxiliary`) from this size is a stable.
const STABLE_M2: f64 = 150.0;
/// In an industrial area: a workshop under this, else industrial.
const INDUSTRIAL_M2: f64 = 250.0;
/// Under this a building is a shed in a business area and a hut where it stands alone.
const SMALL_M2: f64 = 40.0;
/// A house larger than this is an apartment house, or alone a barn.
const HOUSE_M2: f64 = 250.0;
/// A hut for hikers above this is a house.
const HUT_M2: f64 = 120.0;
/// A palace from this size is a row of big models, else one small one.
const BIG_PALACE_M2: f64 = 1500.0;
/// The fewest and the most parts of a row.
const ROW_PARTS: (usize, usize) = (2, 3);
/// So much longer than the building a row may be.
const ROW_SLACK_M: f64 = 0.5;

/// Where a building stands: its group and its part in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Standing {
    /// What its group is.
    pub group: GroupKind,
    /// Its part.
    pub role: Role,
}

/// What an empty category takes its models from, the first that has any.
#[must_use]
pub fn neighbours(category: Category) -> &'static [Category] {
    use Category as C;
    match category {
        C::RowHouse | C::Apartment => &[C::House],
        C::Office => &[C::Shop, C::House],
        C::Hotel => &[C::Apartment],
        C::Chapel => &[C::Church, C::Hut],
        C::School | C::Police => &[C::Office],
        C::Hospital => &[C::School],
        C::FireStation => &[C::Garage],
        C::Stable => &[C::Barn],
        C::Greenhouse | C::Garage | C::Hut => &[C::Shed],
        C::Workshop => &[C::Warehouse, C::Barn],
        C::Industrial => &[C::Warehouse],
        C::House
        | C::Castle
        | C::Palace
        | C::Shop
        | C::Church
        | C::Barn
        | C::Warehouse
        | C::Shed
        | C::Station
        | C::Special => &[],
    }
}

/// What a tag says.
#[derive(Clone, Copy)]
enum Says {
    Is(Category),
    /// A house, or a row house where it touches others.
    House,
    /// Lived in; what kind, its size says.
    Home,
    /// Chapel or church by its size.
    Worship,
    /// A stable when large, else by the farm sizes.
    Farm,
}

fn of_building(value: &str) -> Option<Says> {
    use Category as C;
    Some(Says::Is(match value {
        "church" | "cathedral" | "monastery" => C::Church,
        "chapel" => C::Chapel,
        "school" | "kindergarten" | "college" | "university" => C::School,
        "hospital" | "clinic" => C::Hospital,
        "fire_station" => C::FireStation,
        "police" => C::Police,
        "townhall" | "government" | "office" => C::Office,
        "retail" | "supermarket" | "shop" | "kiosk" => C::Shop,
        "hotel" => C::Hotel,
        "train_station" | "station" => C::Station,
        "industrial" | "manufacture" => C::Industrial,
        "warehouse" | "hangar" => C::Warehouse,
        "workshop" => C::Workshop,
        "garage" | "garages" => C::Garage,
        "shed" => C::Shed,
        "hut" | "cabin" => C::Hut,
        "greenhouse" | "glasshouse" => C::Greenhouse,
        "barn" => C::Barn,
        "stable" | "sty" => C::Stable,
        "detached" | "bungalow" | "villa" | "farm" | "farmhouse" => C::House,
        "terrace" => C::RowHouse,
        "apartments" | "dormitory" => C::Apartment,
        "house" | "semidetached_house" => return Some(Says::House),
        // a home for the old or the sick is a large house of its place
        "residential" | "nursing_home" | "social_facility" | "childcare" => {
            return Some(Says::Home);
        }
        "farm_auxiliary" | "cowshed" => return Some(Says::Farm),
        _ => return None,
    }))
}

/// What `amenity`, `shop` and the other keys of a use say.
fn of_use(key: &str, value: &str) -> Option<Says> {
    use Category as C;
    let any = !matches!(value, "" | "no" | "vacant");
    Some(Says::Is(match (key, value) {
        ("amenity", "place_of_worship") => return Some(Says::Worship),
        ("amenity", "monastery") | ("historic", "church" | "monastery") => C::Church,
        ("historic", "chapel" | "wayside_chapel" | "wayside_shrine") => C::Chapel,
        ("amenity", "nursing_home" | "social_facility" | "childcare") => return Some(Says::Home),
        ("amenity", "school" | "kindergarten" | "college" | "university") => C::School,
        ("amenity", "hospital" | "clinic") => C::Hospital,
        ("amenity", "fire_station") => C::FireStation,
        ("amenity", "police") => C::Police,
        (
            "amenity",
            "townhall" | "courthouse" | "community_centre" | "bank" | "post_office" | "doctors"
            | "dentist",
        ) => C::Office,
        (
            "amenity",
            "restaurant" | "pub" | "bar" | "cafe" | "fast_food" | "biergarten" | "ice_cream"
            | "pharmacy" | "marketplace" | "fuel",
        ) => C::Shop,
        ("shop", _) if any => C::Shop,
        ("office", _) if any => C::Office,
        ("craft", _) if any => C::Workshop,
        ("tourism", "hotel" | "hostel" | "motel") => C::Hotel,
        ("tourism", "guest_house" | "chalet") => C::House,
        ("tourism", "alpine_hut" | "wilderness_hut") => C::Hut,
        ("man_made", "works") => C::Industrial,
        _ => return None,
    }))
}

/// The `castle_type`, but not one that says there is none.
fn castle_type(tags: &Tags) -> Option<&str> {
    let kind = tags.get("castle_type").map(String::as_str);
    kind.filter(|v| !matches!(*v, "" | "no"))
}

/// Whether the tags say that the building is, or was, a castle or a palace.
pub(super) fn has_castle_tag(tags: &Tags) -> bool {
    let value = |key: &str| tags.get(key).map(String::as_str);
    matches!(value("building"), Some("castle" | "palace"))
        || matches!(
            value("historic"),
            Some("castle" | "manor" | "palace" | "fort" | "tower_house")
        )
        || castle_type(tags).is_some()
}

/// Whether the building is a railway station, in use or not.
pub(super) fn is_station(tags: &Tags) -> bool {
    named_by(tags).contains(&Purpose::Station)
}

/// Whether the building is a hut for hikers, by its tags or by those of what is inside it.
pub(super) fn is_mountain_hut(site: &Site) -> bool {
    std::iter::once(&site.tags)
        .chain(&site.inside)
        .any(is_hikers_hut)
}

fn is_hikers_hut(tags: &Tags) -> bool {
    matches!(
        tags.get("tourism").map(String::as_str),
        Some("alpine_hut" | "wilderness_hut")
    )
}

/// The one special thing the tags of a building name, where its `building` says only what shape it has or what else
/// goes on there: it counts before that. A `building` that names another thing, a school or a barn, stays what it is.
fn special_thing(tags: &Tags) -> Option<Says> {
    let value = |key: &str| tags.get(key).map(String::as_str);
    if is_station(tags) {
        return Some(Says::Is(Category::Station));
    }
    let a_shape = matches!(
        value("building"),
        None | Some(
            "yes"
                | "house"
                | "detached"
                | "semidetached_house"
                | "residential"
                | "bungalow"
                | "villa"
                | "farm"
                | "farmhouse"
                | "hut"
                | "cabin"
                | "public"
                | "civic"
        )
    );
    let a_side_use = matches!(
        value("building"),
        Some("hotel" | "commercial" | "retail" | "apartments")
    );
    if is_hikers_hut(tags) && (a_shape || a_side_use) {
        return Some(Says::Is(Category::Hut));
    }
    (a_shape && value("amenity") == Some("place_of_worship")).then_some(Says::Worship)
}

/// Whether the building's own `building` tag makes it a shed, a garage or a farm building.
fn is_farm_or_outbuilding(tags: &Tags) -> bool {
    tags.get("building").is_some_and(|v| {
        OUTBUILDING_KINDS.contains(&v.as_str())
            || matches!(v.as_str(), "barn" | "stable" | "sty" | "cowshed")
    })
}

/// Whether the castle tags of a building count for nothing: an outbuilding stays what it is.
pub(super) fn castle_tag_of_an_outbuilding(tags: &Tags) -> bool {
    is_farm_or_outbuilding(tags) && has_castle_tag(tags)
}

fn is_ruin(tags: &Tags) -> bool {
    let value = |key: &str| tags.get(key).map(String::as_str);
    value("building") == Some("ruins")
        || value("historic") == Some("ruins")
        || value("ruins") == Some("yes")
}

/// Whether the building is a ruin that was no castle: it gets nothing.
pub(super) fn is_bare_ruin(tags: &Tags) -> bool {
    is_ruin(tags) && !has_castle_tag(tags) && !is_station(tags)
}

/// The category of a building with these tags when it is a castle, a palace or a bare ruin
/// ([`Category::Special`]). None for all else.
pub(super) fn castle_or_palace(tags: &Tags) -> Option<Category> {
    if is_bare_ruin(tags) {
        return Some(Category::Special);
    }
    let value = |key: &str| tags.get(key).map(String::as_str);
    if !has_castle_tag(tags)
        || castle_tag_of_an_outbuilding(tags)
        || is_station(tags)
        || matches!(value("building"), Some("church" | "chapel" | "cathedral"))
    {
        return None;
    }
    let defensive = match castle_type(tags) {
        Some(kind) => !matches!(kind, "stately" | "palace" | "manor"),
        None => matches!(value("historic"), Some("fort" | "tower_house")),
    };
    Some(if is_ruin(tags) || defensive {
        Category::Castle
    } else {
        Category::Palace
    })
}

fn own(tags: &Tags) -> Option<Says> {
    let value = |key: &str| tags.get(key).map(String::as_str);
    let building = value("building");
    special_thing(tags)
        .or_else(|| building.and_then(of_building))
        .or_else(|| {
            [
                "amenity", "shop", "tourism", "office", "craft", "historic", "man_made",
            ]
            .iter()
            .find_map(|&key| of_use(key, value(key)?))
        })
        .or_else(|| {
            matches!(building, Some("public" | "civic" | "commercial"))
                .then_some(Says::Is(Category::Office))
        })
}

fn inside(site: &Site) -> Option<Says> {
    let uses = |tags: &Tags, main: bool| {
        ["amenity", "shop", "tourism", "office", "craft"]
            .iter()
            .find_map(|&key| {
                let value = tags.get(key)?;
                let is_main = match key {
                    "amenity" => matches!(
                        value.as_str(),
                        "monastery" | "school" | "hospital" | "townhall" | "fire_station"
                    ),
                    "tourism" => value == "hotel",
                    _ => false,
                };
                if main && !is_main || value == "place_of_worship" {
                    return None;
                }
                of_use(key, value)
            })
    };
    if site.inside.iter().any(is_hikers_hut) {
        return Some(Says::Is(Category::Hut));
    }
    [true, false]
        .iter()
        .find_map(|&main| site.inside.iter().find_map(|tags| uses(tags, main)))
}

fn farm_size(area: f64) -> Category {
    if area < FARM_SHED_M2 {
        Category::Shed
    } else if area < BARN_M2 {
        Category::Workshop
    } else {
        Category::Barn
    }
}

/// Whether the own tags of `site` decide that it is a house (design 6.5): `building=house` and the values like it,
/// `building=residential`, and a use inside that says so. A `building=yes` says nothing, and neither does a barn: they
/// are the buildings whose category the flag of a farm's dwelling changes. A farm or a farmyard that has such a building
/// gets no other dwelling.
#[must_use]
pub(super) fn tags_make_a_house(site: &Site) -> bool {
    let says = castle_or_palace(&site.tags)
        .map(Says::Is)
        .or_else(|| own(&site.tags))
        .or_else(|| inside(site));
    match says {
        Some(Says::Is(category)) => {
            matches!(
                category,
                Category::House | Category::RowHouse | Category::Apartment
            )
        }
        Some(Says::House | Says::Home) => true,
        Some(Says::Worship | Says::Farm) | None => false,
    }
}

/// The category of `site` in a group of this kind. `first_on_farm`: it is the dwelling of its farm. `touches`: it
/// stands wall to wall with another ([`touching`]).
#[must_use]
pub fn category(
    site: &Site,
    group: GroupKind,
    role: Role,
    first_on_farm: bool,
    touches: bool,
) -> Category {
    let area = site.area_m2;
    let row = touches && group == GroupKind::Town && role == Role::Main;
    let house = if row {
        Category::RowHouse
    } else {
        Category::House
    };
    let home = || match area {
        _ if row => Category::RowHouse,
        _ if area > HOUSE_M2 => Category::Apartment,
        _ => Category::House,
    };
    let on_farm = |otherwise: Category| {
        if first_on_farm {
            Category::House
        } else {
            otherwise
        }
    };
    let says = castle_or_palace(&site.tags)
        .map(Says::Is)
        .or_else(|| own(&site.tags))
        .or_else(|| inside(site));
    match says {
        Some(Says::Is(category)) => category,
        Some(Says::House) => house,
        Some(Says::Home) => home(),
        Some(Says::Worship) if area < CHAPEL_M2 => Category::Chapel,
        Some(Says::Worship) => Category::Church,
        Some(Says::Farm) if area >= STABLE_M2 => Category::Stable,
        Some(Says::Farm) => farm_size(area),
        None => {
            let farm = site.around == Some(Landuse::Farmyard)
                || site.around.is_none() && group == GroupKind::Farm;
            if role == Role::Outbuilding {
                return if farm {
                    farm_size(area)
                } else {
                    Category::Shed
                };
            }
            if farm {
                return on_farm(farm_size(area));
            }
            let purposes = purposes(site);
            if purposes.contains(&Purpose::Fuel) {
                return Category::Shop;
            }
            if is_of_a_works(&purposes) {
                return if area < FARM_SHED_M2 {
                    Category::Shed
                } else {
                    Category::Industrial
                };
            }
            match site.around {
                Some(Landuse::Industrial) if area < FARM_SHED_M2 => Category::Shed,
                Some(Landuse::Industrial) if area < INDUSTRIAL_M2 => Category::Workshop,
                Some(Landuse::Industrial) => Category::Industrial,
                Some(Landuse::Commercial | Landuse::Retail) if area < SMALL_M2 => Category::Shed,
                Some(Landuse::Commercial) => Category::Office,
                Some(Landuse::Retail) => Category::Shop,
                None if group == GroupKind::Single && area < SMALL_M2 => Category::Hut,
                None if group == GroupKind::Single && area > HOUSE_M2 && site.setting.farmed => {
                    Category::Barn
                }
                _ => home(),
            }
        }
    }
}

/// For every site whether it stands wall to wall with another main building, less than 0.5 m in reality between
/// them; only asked for main buildings of towns, false for all else.
#[must_use]
pub fn touching(sites: &[Site], groups: &[Group], roles: &[Role], scale: &Scale) -> Vec<bool> {
    let mut touches = vec![false; sites.len()];
    for group in groups.iter().filter(|g| g.kind == GroupKind::Town) {
        let real: Vec<(usize, Rect)> = group
            .members
            .iter()
            .filter(|&&i| roles.get(i) == Some(&Role::Main))
            .filter_map(|&i| {
                let rect = sites.get(i)?.rect;
                let centre = (
                    rect.centre.0 / scale.horizontal,
                    rect.centre.1 / scale.horizontal,
                );
                Some((i, Rect { centre, ..rect }))
            })
            .collect();
        let tree = RTree::bulk_load(
            real.iter()
                .enumerate()
                .map(|(at, (_, rect))| boxed(&rect.corners(), at))
                .collect(),
        );
        for (at, (i, rect)) in real.iter().enumerate() {
            let reach = envelope(&rect.grown(TOUCH_M).corners());
            let near = tree
                .locate_in_envelope_intersecting(reach)
                .filter(|near| near.data != at)
                .filter_map(|near| real.get(near.data))
                .any(|(_, other)| push(rect, other, TOUCH_M).is_some());
            if near && let Some(slot) = touches.get_mut(*i) {
                *slot = true;
            }
        }
    }
    touches
}

/// The models a building can get, by category.
#[derive(Debug)]
pub struct ModelSet<'a> {
    /// Sorted by path; no category is empty.
    models: BTreeMap<Category, Vec<&'a BuildingModel>>,
}

impl<'a> ModelSet<'a> {
    /// Those of `models` that are ever chosen: not special, and with a weight above 0. Of every climate.
    #[must_use]
    pub fn new(models: &'a [BuildingModel]) -> ModelSet<'a> {
        Self::of_models(models.iter())
    }

    /// [`ModelSet::new`] for a map of this climate: without the models that are made for another.
    #[must_use]
    pub fn for_climate(models: &'a [BuildingModel], climate: Climate) -> ModelSet<'a> {
        Self::of_models(
            (models.iter()).filter(|m| m.climate.is_none_or(|made_for| made_for.suits(climate))),
        )
    }

    fn of_models(models: impl Iterator<Item = &'a BuildingModel>) -> ModelSet<'a> {
        let mut by: BTreeMap<Category, Vec<&'a BuildingModel>> = BTreeMap::new();
        for model in models {
            if model.category != Category::Special && model.weight > 0.0 {
                by.entry(model.category).or_default().push(model);
            }
        }
        for list in by.values_mut() {
            list.sort_by(|a, b| a.path.cmp(&b.path));
        }
        ModelSet { models: by }
    }

    fn of(&self, category: Category) -> &[&'a BuildingModel] {
        self.models.get(&category).map_or(&[], Vec::as_slice)
    }

    /// The models of the category that suit the building.
    fn suiting(&self, category: Category, suits: &Suits) -> Vec<&'a BuildingModel> {
        (self.of(category).iter().copied())
            .filter(|model| suits.allows(model))
            .collect()
    }

    /// The suiting models of the category, or of its first neighbour that has any.
    fn or_neighbour(&self, category: Category, suits: &Suits) -> Vec<&'a BuildingModel> {
        std::iter::once(&category)
            .chain(neighbours(category))
            .map(|&c| self.suiting(c, suits))
            .find(|list| !list.is_empty())
            .unwrap_or_default()
    }

    /// The suiting houses of every size, from the cottage to the block of flats.
    pub(super) fn houses(&self, suits: &Suits) -> Vec<&'a BuildingModel> {
        let mut houses = self.suiting(Category::House, suits);
        houses.extend(self.suiting(Category::Apartment, suits));
        houses
    }
}

/// The longer and the shorter half side.
fn sides(rect: &Rect) -> (f64, f64) {
    let (a, b) = rect.half;
    (a.max(b), a.min(b))
}

/// 1 for the same size, falling to 0 the more the sides differ.
fn size_match(site: &Site, model: &BuildingModel) -> f64 {
    let ((long, short), (l, w)) = (sides(&model.shape.rect), sides(&site.rect));
    let off = (long / l).ln().abs() + (short / w).ln().abs();
    if off.is_finite() {
        1.0 / (1.0 + off)
    } else {
        0.0
    }
}

/// Whether each side of the model is 0.7 to 1.25 times that of the building.
#[must_use]
pub fn fits(site: &Site, model: &BuildingModel) -> bool {
    sides_within(site, model, FIT)
}

/// Whether each side of the model is between these parts of that of the building.
fn sides_within(site: &Site, model: &BuildingModel, parts: (f64, f64)) -> bool {
    let ((long, short), (l, w)) = (sides(&model.shape.rect), sides(&site.rect));
    let within = |model: f64, real: f64| (parts.0 * real..=parts.1 * real).contains(&model);
    within(long, l) && within(short, w)
}

/// `building:levels` as a whole number, from 1.
pub(super) fn levels(site: &Site) -> Option<u8> {
    let levels: f64 = site.tags.get("building:levels")?.trim().parse().ok()?;
    (1..=u8::MAX)
        .rev()
        .find(|n| (levels - f64::from(*n)).abs() <= 0.5)
}

fn score(site: &Site, model: &BuildingModel, group: GroupKind, suits: &Suits) -> f64 {
    let storeys = levels(site).map_or(0.0, |levels| match model.storeys.abs_diff(levels) {
        0 => 1.0,
        1 => 0.5,
        _ => 0.0,
    });
    let at_home = match model.style {
        Style::City => group == GroupKind::Town,
        Style::Village => matches!(group, GroupKind::Village | GroupKind::Single),
        Style::Rural => matches!(group, GroupKind::Farm | GroupKind::Single),
        Style::Any => true,
    };
    let sum = 4.0 * size_match(site, model)
        + storeys
        + f64::from(u8::from(model.shape.enterable))
        + 0.5 * f64::from(u8::from(model.loot));
    sum * model.weight * if at_home { 1.0 } else { 0.5 } - FALL_COST * suits.fall_m(model)
}

/// The number that decides between equal scores.
fn lot(seed: u64, site: &Site, model: &BuildingModel) -> u64 {
    let id = site.id.object().feature;
    hash_of(seed, &["building", &id, &model.path], (0, 0), 0)
}

/// Takes the best of `models` by `value`, ties by [`lot`] and then by path.
fn take_best<'a>(
    models: &mut Vec<&'a BuildingModel>,
    site: &Site,
    seed: u64,
    value: impl Fn(&BuildingModel) -> f64,
) -> Option<&'a BuildingModel> {
    let top = models.iter().map(|m| value(m)).max_by(f64::total_cmp)?;
    let (at, _) = models
        .iter()
        .enumerate()
        .filter(|(_, m)| value(m) >= top - TIE)
        .min_by_key(|(_, m)| (lot(seed, site, m), &m.path))?;
    Some(models.remove(at))
}

/// The model of `site` by rules 1 to 4 and 6 of 6.5, looking only at the site itself and at what `suits` it. None:
/// neither the category nor a neighbour of it has a model, or the category is [`Category::Palace`], which is no single
/// model: ask [`palace`] for its parts.
#[must_use]
pub fn provisional<'a>(
    site: &Site,
    category: Category,
    standing: Standing,
    suits: &Suits,
    set: &ModelSet<'a>,
    seed: u64,
) -> Option<&'a BuildingModel> {
    let mut pool = pool(site, category, standing.role, suits, set);
    take_best(&mut pool, site, seed, |m| {
        score(site, m, standing.group, suits)
    })
}

/// The models of which [`provisional`] takes the best.
fn pool<'a>(
    site: &Site,
    category: Category,
    role: Role,
    suits: &Suits,
    set: &ModelSet<'a>,
) -> Vec<&'a BuildingModel> {
    match category {
        Category::Palace => Vec::new(),
        Category::Hut => by_size(site, suits, low(huts(site, suits, set), suits)),
        // the game has a big and a small one
        Category::Station => by_size(site, suits, low(set.or_neighbour(category, suits), suits)),
        // the models of the game are far larger than the schools and clinics of the map
        Category::School | Category::Hospital => match under_limit(site, category, suits, set) {
            Some(under) => by_size(site, suits, under),
            // nothing under the limit: a landmark is chosen as it always was
            None if role == Role::Landmark => low(set.or_neighbour(category, suits), suits),
            None => by_size(site, suits, low(set.or_neighbour(category, suits), suits)),
        },
        // a large house is one of the large houses, or a small block of flats
        Category::Apartment | Category::Hotel => {
            let own = set.suiting(category, suits);
            let all = if category == Category::Hotel && !own.is_empty() {
                own
            } else {
                set.houses(suits)
            };
            by_size(site, suits, low(all, suits))
        }
        _ => {
            let mut all = low(set.or_neighbour(category, suits), suits);
            if role != Role::Landmark {
                return by_size(site, suits, all);
            }
            // what is made for the landmark shows best what it is
            if all.iter().any(|m| m.purpose.is_some()) {
                all.retain(|m| m.purpose.is_some());
            }
            all
        }
    }
}

/// The models for a hut: the huts that may stand there, else the sheds and the small wooden houses. A hut for hikers is
/// no shed, and above [`HUT_M2`] it is a wooden house.
fn huts<'a>(site: &Site, suits: &Suits, set: &ModelSet<'a>) -> Vec<&'a BuildingModel> {
    let for_hikers = is_mountain_hut(site);
    let huts = set.suiting(Category::Hut, suits);
    let too_large = for_hikers && site.area_m2 > HUT_M2;
    if !huts.is_empty() && !too_large {
        return huts;
    }
    let houses = set.houses(suits);
    let wooden: Vec<&'a BuildingModel> = (houses.iter().copied())
        .filter(|m| m.set == Some(HouseSet::Timber))
        .collect();
    let mut found = if wooden.is_empty() { houses } else { wooden };
    if !for_hikers {
        found.extend(set.suiting(Category::Shed, suits));
    }
    if found.is_empty() {
        return set.or_neighbour(Category::Hut, suits);
    }
    found
}

/// The suiting models of `category` that cover at most [`LANDMARK_MOST`] times the real ground of `site`, else those of
/// its neighbours and of the houses. None when there is none.
fn under_limit<'a>(
    site: &Site,
    category: Category,
    suits: &Suits,
    set: &ModelSet<'a>,
) -> Option<Vec<&'a BuildingModel>> {
    let room = LANDMARK_MOST * site.area_m2;
    let under = |models: Vec<&'a BuildingModel>| -> Option<Vec<&'a BuildingModel>> {
        let found: Vec<_> = (models.into_iter())
            .filter(|m| area(m) <= room && suits.low_enough(m))
            .collect();
        (!found.is_empty()).then_some(found)
    };
    under(set.suiting(category, suits)).or_else(|| {
        let mut others: Vec<&'a BuildingModel> = (neighbours(category).iter())
            .flat_map(|&other| set.suiting(other, suits))
            .collect();
        others.extend(set.houses(suits));
        under(others)
    })
}

/// `pool` narrowed to the models that are low enough for the building, else to the lowest of it.
fn low<'a>(mut pool: Vec<&'a BuildingModel>, suits: &Suits) -> Vec<&'a BuildingModel> {
    if pool.iter().any(|m| suits.low_enough(m)) {
        pool.retain(|m| suits.low_enough(m));
        return pool;
    }
    let height = |m: &BuildingModel| {
        if is_hall(m.category) {
            m.shape.height
        } else {
            f64::from(m.storeys)
        }
    };
    if let Some(lowest) = pool.iter().map(|m| height(m)).min_by(f64::total_cmp) {
        pool.retain(|m| height(m) <= lowest + TIE);
    }
    pool
}

/// `pool` narrowed to the models that fit `site` if any does, else to those of the nearest size: the rule of an
/// ordinary building (design 6.5 rule 3). Where the ground falls more under one of these than it can take up, the ones
/// down to half the sides of the building are in it too, and the score weighs size against fall.
///
/// Before that it is narrowed to the houses of the first set of [`Suits::sets`] that has one of about the right size,
/// with the models that belong to no set.
fn by_size<'a>(site: &Site, suits: &Suits, pool: Vec<&'a BuildingModel>) -> Vec<&'a BuildingModel> {
    let pool = of_its_set(site, suits, pool);
    let nearest = (pool.iter())
        .map(|m| size_match(site, m))
        .max_by(f64::total_cmp)
        .unwrap_or(0.0);
    let fitting = pool.iter().any(|m| fits(site, m));
    let of_the_size = |m: &BuildingModel| {
        if fitting {
            fits(site, m)
        } else {
            size_match(site, m) >= nearest - TIE
        }
    };
    let steep = (pool.iter()).any(|m| of_the_size(m) && suits.fall_m(m) > 0.0);
    (pool.into_iter())
        .filter(|m| of_the_size(m) || steep && sides_within(site, m, (LEAST_ON_A_SLOPE, FIT.1)))
        .collect()
}

/// How far the sides of a model are from those of the building: 0 for the same, 0.7 where both are at the edge of what
/// fits.
fn off(site: &Site, model: &BuildingModel) -> f64 {
    1.0 / size_match(site, model).max(f64::MIN_POSITIVE) - 1.0
}

/// The models of `pool` of the first set the building may have that holds a house that fits it, or one that is not much
/// further off than the nearest of all sets; where no set does, those of the first set that has any. With the models that
/// belong to no set. All of `pool` where none of the sets has one.
fn of_its_set<'a>(
    site: &Site,
    suits: &Suits,
    pool: Vec<&'a BuildingModel>,
) -> Vec<&'a BuildingModel> {
    let nearest = (pool.iter().map(|m| off(site, m))).fold(f64::INFINITY, f64::min);
    let found = |m: &BuildingModel, set: HouseSet| m.set.is_none_or(|of| of == set);
    let about = |m: &BuildingModel| fits(site, m) || off(site, m) <= nearest + SET_BEFORE_SIZE;
    let holds = |set: HouseSet, about: &dyn Fn(&BuildingModel) -> bool| {
        pool.iter().any(|m| found(m, set) && about(m))
    };
    let set = (suits.sets.iter().copied())
        .find(|&set| holds(set, &about))
        .or_else(|| (suits.sets.iter().copied()).find(|&set| holds(set, &|_| true)));
    match set {
        Some(set) => pool.into_iter().filter(|m| found(m, set)).collect(),
        None => pool,
    }
}

fn close(of: &BuildingModel, to: &BuildingModel) -> bool {
    let ((a, b), (l, w)) = (sides(&of.shape.rect), sides(&to.shape.rect));
    (a - l).abs() <= VARY_SHARE * l && (b - w).abs() <= VARY_SHARE * w
}

/// Rule 5: goes through the chosen sites (index into `sites`, its model) in the order of their ids. A model that one
/// of the three nearest sites done has is replaced by the best other one of its category that none of them has, is
/// within 10 % of its length and width and `fits` (site, the model now, the one instead). Row houses, castles,
/// palaces and landmarks keep theirs. `standing` and `suits` are those of every site. Gives the models in the order of `chosen`.
#[must_use]
pub fn vary<'a>(
    chosen: &[(usize, &'a BuildingModel)],
    sites: &[Site],
    standing: &[Standing],
    suits: &[Suits],
    set: &ModelSet<'a>,
    seed: u64,
    fits: &mut dyn FnMut(usize, &BuildingModel, &BuildingModel) -> bool,
) -> Vec<&'a BuildingModel> {
    let mut models: Vec<&'a BuildingModel> = chosen.iter().map(|c| c.1).collect();
    let mut order: Vec<(&Site, usize, usize)> = chosen
        .iter()
        .enumerate()
        .filter_map(|(at, &(i, _))| Some((sites.get(i)?, i, at)))
        .collect();
    order.sort_by_key(|(site, _, at)| (site.id, *at));
    let mut done: RTree<GeomWithData<[f64; 2], usize>> = RTree::new();
    for (site, i, at) in order {
        let centre = [site.rect.centre.0, site.rect.centre.1];
        if let (Some(&now), Some(&standing), Some(suits)) =
            (models.get(at), standing.get(i), suits.get(i))
            && standing.role != Role::Landmark
            && !matches!(
                now.category,
                Category::RowHouse | Category::Castle | Category::Palace
            )
        {
            let near: Vec<&str> = done
                .nearest_neighbor_iter(centre)
                .take(NEAR)
                .filter_map(|p| models.get(p.data))
                .map(|m| m.path.as_str())
                .collect();
            if near.contains(&now.path.as_str()) {
                // a house varies among the houses of its set that fit the building too, not only those of one size, and
                // where not even its own does, among those that are not much further off
                let of_a_set = now.set.is_some() && is_a_house(now.category);
                let all = if of_a_set {
                    set.houses(suits)
                } else {
                    set.suiting(now.category, suits)
                };
                let too_far = !sides_within(site, now, FIT);
                let alike = |m: &BuildingModel| {
                    close(m, now)
                        || of_a_set
                            && (sides_within(site, m, FIT)
                                || too_far && off(site, m) <= off(site, now) + SET_BEFORE_SIZE)
                };
                let mut others: Vec<&'a BuildingModel> = (all.into_iter())
                    .filter(|m| !near.contains(&m.path.as_str()) && m.set == now.set && alike(m))
                    .filter(|m| suits.low_enough(m) || no_higher(now, m))
                    .collect();
                while let Some(other) = take_best(&mut others, site, seed, |m| {
                    score(site, m, standing.group, suits)
                }) {
                    if fits(i, now, other) {
                        if let Some(slot) = models.get_mut(at) {
                            *slot = other;
                        }
                        break;
                    }
                }
            }
        }
        done.insert(GeomWithData::new(centre, at));
    }
    models
}

fn is_a_house(category: Category) -> bool {
    matches!(category, Category::House | Category::Apartment)
}

/// Whether `other` may stand where `first` was chosen to: what it is made for and the places it may stand in are no
/// narrower than what is known of the building through `first`, and it is no higher than that or than any building may
/// be.
fn stands_for(first: &BuildingModel, other: &BuildingModel) -> bool {
    no_higher(first, other)
        && (other.purpose.is_none() || other.purpose == first.purpose)
        && (other.places.is_empty() || other.places.iter().any(|p| first.places.contains(p)))
}

fn area(model: &BuildingModel) -> f64 {
    4.0 * model.shape.rect.half.0 * model.shape.rect.half.1
}

/// The largest of `models` that is smaller than `than` by `of`; of equal ones the first by path.
fn next_below<'a>(
    than: &BuildingModel,
    models: impl Iterator<Item = &'a BuildingModel>,
    of: impl Fn(&BuildingModel) -> f64,
) -> Option<&'a BuildingModel> {
    let limit = of(than) - TIE;
    models
        .filter(|m| of(m) < limit)
        .max_by(|a, b| of(a).total_cmp(&of(b)).then_with(|| b.path.cmp(&a.path)))
}

/// The next smaller model of the category by area, for a landmark that does not fit. Not for the parts of a palace
/// ([`smaller_palace`]).
#[must_use]
pub fn smaller<'a>(than: &BuildingModel, set: &ModelSet<'a>) -> Option<&'a BuildingModel> {
    let all = set.of(than.category).iter().copied();
    next_below(than, all.filter(|m| stands_for(than, m)), area)
}

/// The next lower model of the category by height, for a site without a height: one that is larger than `than` on
/// neither side, and only when there is none any lower one. The caller checks room, fit and budget again.
#[must_use]
pub fn shorter<'a>(than: &BuildingModel, set: &ModelSet<'a>) -> Option<&'a BuildingModel> {
    let (long, short) = sides(&than.shape.rect);
    let no_larger = |m: &&BuildingModel| {
        let (l, w) = sides(&m.shape.rect);
        l <= long + TIE && w <= short + TIE
    };
    let all = || (set.of(than.category).iter().copied()).filter(|m| stands_for(than, m));
    let height = |m: &BuildingModel| m.shape.height;
    next_below(than, all().filter(no_larger), height).or_else(|| next_below(than, all(), height))
}

/// What may stand in for a building whose model chosen first does not fit (Ruling 64, design 6.5): the models of the
/// category of `first` whose longer and shorter side are within [`MOST_OF_REAL`] and, unless it is a landmark,
/// [`LEAST_OF_REAL`] of the sides of the real building `wall`, and whose outline has a smaller area than that of
/// `first`. The houses of its own set first, then those of `look`, the set of its place; one of another set stands in only
/// for a landmark and where no `look` is known. Of each set the largest area first, ties by path, so that the order of
/// `set` counts for nothing. Height is of no account: what helps with room and ground is a smaller outline. A model made
/// for one thing stands in only for another of the same, and one with places only for one that may stand in one of them.
///
/// A model whose sides are both within 5 % of `first`, or of one already in the list, is left out: it would fail for
/// the same reason. A `wall` without a size leaves the sides free.
#[must_use]
pub fn stand_ins<'a>(
    first: &BuildingModel,
    wall: &Rect,
    landmark: bool,
    look: Option<HouseSet>,
    set: &ModelSet<'a>,
) -> Vec<&'a BuildingModel> {
    let largest = area(first) - TIE;
    let (real_long, real_short) = sides(wall);
    let sized = real_long > 0.0 && real_short > 0.0;
    let wanted = [first.set, look];
    let rank =
        |m: &BuildingModel| (wanted.iter().position(|set| m.set == *set)).unwrap_or(wanted.len());
    let mut candidates: Vec<(f64, &'a BuildingModel)> = set
        .of(first.category)
        .iter()
        .copied()
        .filter(|model| area(model) < largest && stands_for(first, model))
        .filter(|model| {
            let (long, short) = sides(&model.shape.rect);
            !sized || (within(long, real_long, landmark) && within(short, real_short, landmark))
        })
        .filter(|m| landmark || look.is_none() || m.set.is_none() || rank(m) < wanted.len())
        .map(|model| (area(model), model))
        .collect();
    candidates.sort_by(|a, b| {
        (rank(a.1).cmp(&rank(b.1)))
            .then(b.0.total_cmp(&a.0))
            .then_with(|| a.1.path.cmp(&b.1.path))
    });
    let mut found: Vec<&'a BuildingModel> = Vec::new();
    for (_, model) in candidates {
        let size = sides(&model.shape.rect);
        let near = std::iter::once(first)
            .chain(found.iter().copied())
            .any(|one| of_the_same_size(size, sides(&one.shape.rect)));
        if !near {
            found.push(model);
        }
    }
    found
}

/// Whether a side of `side` is within [`MOST_OF_REAL`] of the real one and, unless it is a landmark, within
/// [`LEAST_OF_REAL`] of it.
fn within(side: f64, real: f64, landmark: bool) -> bool {
    side <= MOST_OF_REAL * real + SIDE_SLACK_M
        && (landmark || side >= LEAST_OF_REAL * real - SIDE_SLACK_M)
}

/// Whether two sizes are of the same, both sides within [`SAME_SIZE`] of each other.
fn of_the_same_size(a: (f64, f64), b: (f64, f64)) -> bool {
    let alike = |x: f64, y: f64| (x - y).abs() <= SAME_SIZE * y.abs();
    alike(a.0, b.0) && alike(a.1, b.1)
}

/// One model of a building that is made of several. The frame of the whole has its x axis (along) on the long side
/// of the building and its y axis (across) a quarter turn counter-clockwise from that; the front, with the doors,
/// looks towards negative across.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Part<'a> {
    /// The model.
    pub model: &'a BuildingModel,
    /// Where the middle of the model's rectangle is, in map metres from the middle of the whole: along.
    pub along: f64,
    /// And across.
    pub across: f64,
    /// The turn of the model in the frame of the whole, in radians clockwise: with 0 its x axis runs along and its z
    /// axis across.
    pub yaw: f64,
}

impl<'a> ModelSet<'a> {
    /// The models that can be `size` in a palace and have a size, sorted by path.
    fn of_palace(&self, size: PalaceSize) -> Vec<&'a BuildingModel> {
        let has_size = |v: f64| v.is_finite() && v > 0.0;
        let mut found: Vec<&'a BuildingModel> = self
            .models
            .values()
            .flatten()
            .copied()
            .filter(|m| {
                let (a, b) = m.shape.rect.half;
                m.palace == Some(size) && has_size(a) && has_size(b)
            })
            .collect();
        found.sort_by(|a, b| a.path.cmp(&b.path));
        found
    }
}

/// The turn that lays the long side of `model` along. The models of the game whose long side is their x axis have
/// their front on the -z side, which this keeps towards negative across.
fn turn(model: &BuildingModel) -> f64 {
    let (x, z) = model.shape.rect.along;
    let yaw = z.atan2(x);
    if yaw.is_finite() { yaw } else { 0.0 }
}

/// `count` of the big models in a row, wall to wall, fronts in one line: the first at both ends, the second between.
fn row<'a>(big: &[&'a BuildingModel], count: usize) -> Vec<Part<'a>> {
    let Some(&end) = big.first() else {
        return Vec::new();
    };
    let middle = big.get(1).copied().unwrap_or(end);
    let models: Vec<&'a BuildingModel> = (0..count)
        .map(|i| {
            if i == 0 || i + 1 == count {
                end
            } else {
                middle
            }
        })
        .collect();
    let length: f64 = models.iter().map(|m| 2.0 * m.shape.rect.half.0).sum();
    let depth = models
        .iter()
        .map(|m| m.shape.rect.half.1)
        .fold(0.0, f64::max);
    let mut from = -length / 2.0;
    models
        .into_iter()
        .map(|model| {
            let (half, deep) = model.shape.rect.half;
            let along = from + half;
            from += 2.0 * half;
            Part {
                model,
                along,
                across: deep - depth,
                yaw: turn(model),
            }
        })
        .collect()
}

fn alone<'a>(small: &[&'a BuildingModel]) -> Vec<Part<'a>> {
    small
        .first()
        .map(|&model| Part {
            model,
            along: 0.0,
            across: 0.0,
            yaw: turn(model),
        })
        .into_iter()
        .collect()
}

/// The models of a palace at `site`: from 1500 m² real a row of two or three big ones, as many as fit into its long
/// side on the map (the row may be 0.5 m longer than that side; two also where not even they fit), else one small
/// one. Empty when the set has no model for it: then it is a category without a
/// model.
#[must_use]
pub fn palace<'a>(site: &Site, scale: &Scale, set: &ModelSet<'a>) -> Vec<Part<'a>> {
    if site.area_m2.is_nan() || site.area_m2 < BIG_PALACE_M2 {
        return alone(&set.of_palace(PalaceSize::Small));
    }
    let big = set.of_palace(PalaceSize::Big);
    let long = site.long_m * scale.horizontal;
    let fits = |count: &usize| {
        let row = row(&big, *count);
        whole(&row).is_some_and(|w| 2.0 * w.half.0 <= long + ROW_SLACK_M)
    };
    let (fewest, most) = ROW_PARTS;
    let count = (fewest..=most).rev().find(fits).unwrap_or(fewest);
    row(&big, count)
}

/// What a palace of these parts takes when there is no room: a row one part less down to two, then the small one,
/// then nothing.
#[must_use]
pub fn smaller_palace<'a>(parts: &[Part<'a>], set: &ModelSet<'a>) -> Vec<Part<'a>> {
    match parts {
        [] => Vec::new(),
        [only] if only.model.palace == Some(PalaceSize::Small) => Vec::new(),
        _ if parts.len() > ROW_PARTS.0 => row(&set.of_palace(PalaceSize::Big), parts.len() - 1),
        _ => alone(&set.of_palace(PalaceSize::Small)),
    }
}

/// The rectangle around all parts, in their frame ([`Part`]), so that they can be placed as one thing. None without
/// parts.
#[must_use]
pub fn whole(parts: &[Part]) -> Option<Rect> {
    let mut half: Option<(f64, f64)> = None;
    for part in parts {
        let (long, deep) = part.model.shape.rect.half;
        let (a, b) = half.unwrap_or_default();
        half = Some((
            a.max(part.along.abs() + long),
            b.max(part.across.abs() + deep),
        ));
    }
    half.map(|half| Rect {
        centre: (0.0, 0.0),
        along: (1.0, 0.0),
        half,
    })
}
