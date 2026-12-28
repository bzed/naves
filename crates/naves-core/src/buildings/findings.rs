// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The findings about the buildings as built (design 6.10), for `build/report.json`: a landmark that was dropped, a
//! building whose doors have no free ground, a pad at its limit, a category that no model of the install has, a model
//! that an edit names and no archive has, a building the user put that stands with a step or with a foundation in the
//! air, and a building that stands wrong where the user did not put it (a bug of Náves).
//!
//! What is here is a pure function of the plan, the buildings of OpenStreetMap, what stands, the map as built and the
//! terrain before and after: the same input gives the same findings, in the order of the rules and then of the ids.

use std::collections::BTreeMap;

use super::ground::{GroundFault, STEP_M, TOLERANCE_M, move_max_m};
use super::plan::{BuildingPlan, DropReason};
use super::read::Site;
use super::stage::{BuildingsBuilt, Fault, PlacedBuilding};
use super::{BuildingId, Category, Obstacle, Role, UserSite, UserSites, name_of};
use crate::flat::{Point, Rect, overlap_area, push, smallest_rect};
use crate::surround::{KeepKind, Outline, Surroundings, ring_holds};
use crate::validate::{Rule, Violation};

/// How near to its limit a pad may be moved before the finding tells of it, in metres: one that is moved by more than
/// its limit less this is at its limit. What is nearer than that is counted in the report instead
/// (`earth.near_limit`), as most pads of a hill are shaped up to their limit.
const PAD_AT_LIMIT_M: f64 = 0.1;
/// How many ids one finding of a category names.
const NAMED_IDS: usize = 5;

/// What [`findings`] reads: the plan, the buildings of OpenStreetMap, what stands, the map as built and the terrain
/// before and after the buildings shaped it.
pub struct FindingsInput<'a> {
    /// What [`super::plan`] chose.
    pub plan: &'a BuildingPlan<'a>,
    /// The buildings of OpenStreetMap, in the order the plan read them: [`BuildingPlan::roles`] and
    /// [`BuildingPlan::categories`] are in that order too.
    pub sites: &'a [Site],
    /// The buildings that stand, and what became of the rest.
    pub built: &'a BuildingsBuilt,
    /// What [`super::check_built`] found of the buildings that stand.
    pub faults: &'a [(BuildingId, Fault)],
    /// The roads, rails, water and lots as built.
    pub around: &'a Surroundings,
    /// The outlines of the models the user placed and of the ones they replaced: the build keeps the outline of every
    /// solid object as a [`KeepKind::PlacedModel`] ring of `around`, the pieces of the roads among them, so this is how
    /// a finding tells a model the user put from a piece of road.
    pub placed: &'a Surroundings,
    /// How far the ground under each building that stands was moved ([`super::ground::pads_moved`]), in metres by
    /// building id: what the finding of a pad at its limit reads, and the report counts from the same reading.
    pub pads: &'a BTreeMap<BuildingId, f64>,
    /// What the user decided of the buildings.
    pub user: &'a UserSites,
    /// The side of the map, in map metres.
    pub map_m: f64,
}

/// A building as a finding names it: `"Farm house" (way/7)`, or `way/7` where its tags say no name.
fn label(site: &Site) -> String {
    match site.tags.get("name") {
        Some(name) if !name.trim().is_empty() => format!("\"{name}\" ({})", name_of(site.id)),
        _ => name_of(site.id),
    }
}

/// What a building is, for a finding, with its article: "a church", "an office building", "a fire station", or "a
/// building" where the plan did not get as far as saying what it would be built as.
fn what_it_is(category: Option<Category>) -> &'static str {
    match category {
        Some(Category::House) => "a house",
        Some(Category::RowHouse) => "a row house",
        Some(Category::Apartment) => "an apartment block",
        Some(Category::Shop) => "a shop",
        Some(Category::Office) => "an office building",
        Some(Category::Hotel) => "a hotel",
        Some(Category::Church) => "a church",
        Some(Category::Chapel) => "a chapel",
        Some(Category::School) => "a school",
        Some(Category::Hospital) => "a hospital",
        Some(Category::FireStation) => "a fire station",
        Some(Category::Police) => "a police station",
        Some(Category::Barn) => "a barn",
        Some(Category::Stable) => "a stable",
        Some(Category::Greenhouse) => "a greenhouse",
        Some(Category::Workshop) => "a workshop",
        Some(Category::Warehouse) => "a warehouse",
        Some(Category::Industrial) => "an industrial building",
        Some(Category::Garage) => "a garage",
        Some(Category::Shed) => "a shed",
        Some(Category::Hut) => "a hut",
        Some(Category::Station) => "a railway station",
        Some(Category::Castle) => "a castle",
        Some(Category::Palace) => "a palace",
        // a ruin that was no castle, or a building the plan did not get as far as saying what it would be
        None | Some(Category::Special) => "a building",
    }
}

/// What a building is in plain words, without the article a finding puts in front of it: `house`, `barn`,
/// `office building`, and `building` where the plan did not get as far as saying what it would be built as.
#[must_use]
pub fn kind_words(category: Option<Category>) -> &'static str {
    let words = what_it_is(category);
    words
        .strip_prefix("a ")
        .or_else(|| words.strip_prefix("an "))
        .unwrap_or(words)
}

/// Why the install has no model for a building of `category`, in plain words, as a clause of a finding: what a model
/// of a category is differs, and a palace is none of the category at all.
fn no_model_clause(category: Option<Category>) -> String {
    match category {
        // a palace is built of the models of its parts, none of the category itself ([`super::palace`])
        Some(Category::Palace) => "no model of the parts of a palace is in the install".to_string(),
        // a ruin that was no castle gets no model at all (design 6.2)
        Some(Category::Special) => "a ruin that was no castle gets no model".to_string(),
        // a station is reserved for the railway work and only keeps its ground free (design 6.2): the game has
        // stations, so it is not the install that lacks one
        Some(Category::Station) => {
            "stations are not built yet, their ground is kept free for the railway".to_string()
        }
        Some(other) => format!(
            "no model of {} nor of a category near it is in the install",
            what_it_is(Some(other))
        ),
        None => "no model of it nor of a category near it is in the install".to_string(),
    }
}

/// Why a building is dropped, in plain words: what [`DropReason::NoModel`] says depends on what a model of the
/// category would be.
fn why_dropped(reason: DropReason, category: Option<Category>) -> String {
    match reason {
        DropReason::Density => "the density limit of its group leaves no place for it".to_string(),
        DropReason::NoRoom => "there was no room for it".to_string(),
        DropReason::NoHeight => "nowhere within its reach was ground that takes it".to_string(),
        DropReason::NoModel => no_model_clause(category),
        DropReason::UserDeleted => "the user took it away".to_string(),
        DropReason::NotYet => "villages and towns are not built yet".to_string(),
    }
}

/// What a building stands too near to, in plain words.
fn obstacle_words(obstacle: Obstacle) -> &'static str {
    match obstacle {
        Obstacle::SmallRoad => "a small road",
        Obstacle::MainRoad => "a main road",
        Obstacle::RailBed => "a rail bed",
        Obstacle::Water => "water",
        Obstacle::Lot => "a lot",
        Obstacle::Building => "another building",
        Obstacle::PlacedModel => "a model the user placed",
        Obstacle::Entrance => "the ground in front of a door",
    }
}

/// Why the ground under a building is wrong, in plain words, as a clause.
fn ground_words(fault: GroundFault) -> String {
    match fault {
        GroundFault::Buried { over_m } => {
            format!("the ground stands {over_m:.2} m above its floor")
        }
        GroundFault::Hanging { gap_m } => format!("its foundation hangs {gap_m:.2} m in the air"),
        GroundFault::NoData => "the ground under it is not on the map".to_string(),
    }
}

/// Why the ground under a building is wrong, as what the building has.
fn ground_thing(fault: GroundFault) -> String {
    match fault {
        GroundFault::Buried { over_m } => format!("the ground {over_m:.2} m above its floor"),
        GroundFault::Hanging { gap_m } => format!("a foundation {gap_m:.2} m in the air"),
        GroundFault::NoData => "no known ground under it".to_string(),
    }
}

/// What is wrong with a building, in plain words.
fn fault_words(fault: Fault) -> String {
    match fault {
        Fault::Overlap(other) => format!("it overlaps the building {}", name_of(other)),
        Fault::On(obstacle) => format!("it stands too near {}", obstacle_words(obstacle)),
        Fault::Ground(ground) => ground_words(ground),
    }
}

/// The smallest rectangle around the corners of an outline, for the overlap of two buildings.
fn walls(outline: &[Point]) -> Rect {
    smallest_rect(outline).unwrap_or(Rect {
        centre: outline.first().copied().unwrap_or((0.0, 0.0)),
        along: (1.0, 0.0),
        half: (0.0, 0.0),
    })
}

/// The rectangle of a line piece, with no width.
fn piece(a: Point, b: Point) -> Rect {
    let way = (b.0 - a.0, b.1 - a.1);
    let length = way.0.hypot(way.1);
    Rect {
        centre: (a.0.midpoint(b.0), a.1.midpoint(b.1)),
        along: if length > 0.0 {
            (way.0 / length, way.1 / length)
        } else {
            (1.0, 0.0)
        },
        half: (length / 2.0, 0.0),
    }
}

/// Whether `outline` comes into `rect`: a piece of it crosses or touches the rectangle, a ring holds its middle, or one
/// of the corners of a ring lies in it. A ring is the area it keeps: what lies in one of its holes, an island in a lake,
/// meets nothing, and what crosses the edge of a hole meets.
fn meets(rect: &Rect, outline: &Outline) -> bool {
    let near = |a: Point, b: Point, half: f64| push(rect, &piece(a, b), half).is_some();
    match outline {
        Outline::Strip { line, half_m } => {
            let half = if half_m.is_finite() {
                half_m.max(0.0)
            } else {
                0.0
            };
            line.iter().any(|&p| rect.distance(p) <= half)
                || line.windows(2).any(|pair| match pair {
                    &[a, b] => near(a, b, half),
                    _ => false,
                })
        }
        Outline::Ring { outer, holes } => {
            ring_holds(outer, holes, rect.centre)
                || outer.iter().any(|&p| rect.contains(p))
                || std::iter::once(outer).chain(holes).any(|ring| {
                    ring.iter()
                        .copied()
                        .zip(ring.iter().copied().cycle().skip(1))
                        .any(|(a, b)| near(a, b, 0.0))
                })
        }
    }
}

/// Whether what this kind of shape is keeps a front from being free: the deck of a road bridge, the bed or the deck of
/// a railway, and water. A road itself is no such thing, and a lot is none either: buildings stand along roads and
/// beside car parks on purpose. Nor is a [`KeepKind::PlacedModel`] ring of `around` one: the build keeps the outline of
/// every solid object that way, the pieces of a road, the junctions and the caps among them, so the models the user put
/// are handed in on their own ([`FindingsInput::placed`]).
fn blocks_a_front(kind: KeepKind) -> bool {
    matches!(
        kind,
        KeepKind::Deck | KeepKind::RailBed | KeepKind::WaterBank
    )
}

/// What a shape of the map as built is, where it stands in front of a door.
fn in_the_way(kind: KeepKind) -> &'static str {
    match kind {
        KeepKind::Deck => "a bridge deck",
        KeepKind::RailBed => "a rail bed",
        KeepKind::WaterBank => "water",
        _ => "something on the ground",
    }
}

/// The outlines of the models the user put, without the ones that are a building the user put itself: its own model
/// comes back among the outlines of what stands, and that does not stand in front of its own doors.
fn user_models(
    input: &FindingsInput<'_>,
    buildings: &BTreeMap<BuildingId, Vec<&PlacedBuilding>>,
) -> Vec<Outline> {
    let own: Vec<&[Point]> = buildings
        .values()
        .flatten()
        .filter(|part| part.by_user)
        .map(|part| part.outline.as_slice())
        .collect();
    input
        .placed
        .kept
        .iter()
        .filter(|shape| match &shape.outline {
            Outline::Ring { outer, .. } => !own.contains(&outer.as_slice()),
            Outline::Strip { .. } => true,
        })
        .map(|shape| shape.outline.clone())
        .collect()
}

/// What keeps the ground in front of a door from being free, in plain words: the empty list where it is free. The
/// walls are the walls of every part of every building that stands, with the part whose door this is: the door of one
/// part of a palace looks at the walls of the others, not at its own.
fn front_trouble(
    front: &Rect,
    own: (BuildingId, u32),
    walls_of: &[(BuildingId, u32, Rect)],
    blockers: &[(&'static str, Outline)],
    map_m: f64,
) -> Vec<String> {
    let mut trouble = Vec::new();
    let on_map = front
        .corners()
        .iter()
        .all(|&(x, y)| (0.0..=map_m).contains(&x) && (0.0..=map_m).contains(&y));
    if !on_map {
        trouble.push("no ground on the map".to_string());
    }
    for (other, slot, walls) in walls_of {
        if (*other, *slot) == own || overlap_area(front, walls) <= 0.0 {
            continue;
        }
        let words = if *other == own.0 {
            "another part of it".to_string()
        } else {
            format!("the building {}", name_of(*other))
        };
        if !trouble.contains(&words) {
            trouble.push(words);
        }
    }
    for (words, outline) in blockers {
        if meets(front, outline) && !trouble.iter().any(|told| told == words) {
            trouble.push((*words).to_string());
        }
    }
    trouble
}

/// What keeps the ground in front of every door of a building from being free, in plain words.
fn one_in_front_of_them(trouble: &[String]) -> String {
    let named = match trouble.split_last() {
        Some((tail, [])) => tail.clone(),
        Some((tail, head)) => format!("{} and {tail}", head.join(", ")),
        None => String::new(),
    };
    let verb = if trouble.len() == 1 {
        "blocks"
    } else {
        "block"
    };
    format!("{named} {verb} each of them")
}

/// The buildings that stand, by id: a palace is one building of several parts.
fn standing(built: &BuildingsBuilt) -> BTreeMap<BuildingId, Vec<&PlacedBuilding>> {
    let mut found: BTreeMap<BuildingId, Vec<&PlacedBuilding>> = BTreeMap::new();
    for building in &built.buildings {
        found.entry(building.id).or_default().push(building);
    }
    found
}

/// A finding with the rule and the building it is about, for the order of the list.
type Found = (Rule, BuildingId, Violation);

/// One finding for a building, about `rule`, at `at`.
fn told(rule: Rule, id: BuildingId, at: Point, message: String) -> Found {
    (rule, id, Violation { rule, at, message })
}

/// The landmarks that were dropped, and the buildings the user wants back that were (design 6.9): where it was dropped
/// for want of room, of ground or of a model.
fn landmarks_dropped(input: &FindingsInput<'_>, index: &BTreeMap<BuildingId, usize>) -> Vec<Found> {
    let mut found = Vec::new();
    for (id, reason) in &input.built.dropped {
        if !matches!(
            reason,
            DropReason::NoRoom | DropReason::NoHeight | DropReason::NoModel
        ) {
            continue;
        }
        let Some(&i) = index.get(id) else {
            continue;
        };
        if input.plan.roles.get(i) != Some(&Role::Landmark) {
            continue;
        }
        let Some(site) = input.sites.get(i) else {
            continue;
        };
        let category = input.plan.categories.get(i).copied().flatten();
        let what = what_it_is(category);
        // a building the user wants back counts like a landmark in the plan, and is told as what it is
        let who = if input.user.by_id.get(id) == Some(&UserSite::Wanted) {
            format!("The building {} ({what}) that you want back", label(site))
        } else {
            format!("The landmark {} ({what})", label(site))
        };
        found.push(told(
            Rule::LandmarkDropped,
            *id,
            site.rect.centre,
            format!("{who} is dropped: {}", why_dropped(*reason, category)),
        ));
    }
    found
}

/// The buildings of which no door has free ground in front of it (design 6.7).
fn no_free_entrances(
    input: &FindingsInput<'_>,
    buildings: &BTreeMap<BuildingId, Vec<&PlacedBuilding>>,
) -> Vec<Found> {
    let walls_of: Vec<(BuildingId, u32, Rect)> = buildings
        .iter()
        .flat_map(|(id, parts)| {
            parts
                .iter()
                .map(move |part| (*id, part.slot, walls(&part.outline)))
        })
        .collect();
    let blockers: Vec<(&'static str, Outline)> = input
        .around
        .kept
        .iter()
        .filter(|shape| blocks_a_front(shape.kind))
        .map(|shape| (in_the_way(shape.kind), shape.outline.clone()))
        .chain(
            user_models(input, buildings)
                .into_iter()
                .map(|outline| ("a model the user placed", outline)),
        )
        .collect();
    let mut found = Vec::new();
    for (id, parts) in buildings {
        let fronts: Vec<Rect> = parts
            .iter()
            .flat_map(|part| part.fronts.iter().copied())
            .collect();
        if fronts.is_empty() {
            continue;
        }
        let mut trouble: Vec<String> = Vec::new();
        let mut one_is_free = false;
        for part in parts {
            for front in &part.fronts {
                let in_the_way =
                    front_trouble(front, (*id, part.slot), &walls_of, &blockers, input.map_m);
                if in_the_way.is_empty() {
                    one_is_free = true;
                    break;
                }
                for words in in_the_way {
                    if !trouble.contains(&words) {
                        trouble.push(words);
                    }
                }
            }
        }
        if one_is_free {
            continue;
        }
        let Some(part) = parts.first() else {
            continue;
        };
        found.push(told(
            Rule::BuildingNoFreeEntrance,
            *id,
            part.at,
            format!(
                "No door of the building {} ({}) has free ground in front of it: {}",
                name_of(*id),
                part.model,
                one_in_front_of_them(&trouble)
            ),
        ));
    }
    found
}

/// The pads of one kind of earth that are at their limit: what is among them, and the buildings with how far their
/// ground was moved.
#[derive(Default)]
struct Pads {
    /// A landmark is among them.
    landmark: bool,
    /// A building the user put is among them.
    by_user: bool,
    /// The buildings and how far their ground was moved, at the place they stand.
    moved: Vec<(BuildingId, f64, Point)>,
}

/// What may move the ground under a building of a kind of earth, in plain words: a landmark and a building the user put
/// share the 4 m (design 6.8, step 4).
const fn earth_what(landmark: bool, by_user: bool) -> &'static str {
    match (landmark, by_user) {
        (true, true) => "a landmark or a building the user put",
        (true, false) => "a landmark",
        (false, true) => "a building the user put",
        (false, false) => "a building",
    }
}

/// The ground under one building that was moved nearly as far as its limit, in plain words.
fn one_pad(id: BuildingId, moved: f64, limit: f64, what: &str) -> String {
    format!(
        "The ground under the building {} was moved by {moved:.2} m; {limit:.1} m is the most {what} may move it",
        name_of(id)
    )
}

/// The ground under the buildings of one kind of earth that was moved nearly as far as their limit, in plain words: how
/// many there are, and at most [`NAMED_IDS`] of them, the ones moved the most first, with their metres.
fn many_pads(pads: &[(BuildingId, f64, Point)], limit: f64, what: &str) -> String {
    let named: Vec<String> = pads
        .iter()
        .take(NAMED_IDS)
        .map(|(id, moved, _)| format!("{} by {moved:.2} m", name_of(*id)))
        .collect();
    let rest = match pads.len().checked_sub(NAMED_IDS) {
        Some(more @ 1..) => format!(" and {more} more"),
        _ => String::new(),
    };
    format!(
        "The ground under {} buildings was moved nearly as far as {what} may move it; {limit:.1} m is the most: \
         {}{rest}",
        pads.len(),
        named.join(", ")
    )
}

/// The buildings whose pad was moved nearly as far as a house or a landmark may be moved (design 6.8, step 3), as one
/// finding for the 2.5 m of a building and one for the 4 m of a landmark or of a building the user put: a map whose
/// terrain is shaped for a thousand buildings would otherwise be a thousand findings of one shape of its ground.
fn pads_at_their_limit(
    input: &FindingsInput<'_>,
    index: &BTreeMap<BuildingId, usize>,
    buildings: &BTreeMap<BuildingId, Vec<&PlacedBuilding>>,
) -> Vec<Found> {
    // by the earth a building of them may take: the 2.5 m of a building, the 4 m of a landmark or a building the user
    // put (`move_max_m`)
    let mut of_kind: BTreeMap<bool, Pads> = BTreeMap::new();
    for (id, parts) in buildings {
        let Some(&moved) = input.pads.get(id) else {
            continue;
        };
        let landmark = index
            .get(id)
            .is_some_and(|&i| input.plan.roles.get(i) == Some(&Role::Landmark));
        let by_user = parts.iter().any(|part| part.by_user);
        if moved <= move_max_m(landmark, by_user) - PAD_AT_LIMIT_M {
            continue;
        }
        let Some(part) = parts.first() else {
            continue;
        };
        let pads = of_kind.entry(landmark || by_user).or_default();
        pads.landmark |= landmark;
        pads.by_user |= by_user;
        pads.moved.push((*id, moved, part.at));
    }
    let mut found = Vec::new();
    for (kind, mut pads) in of_kind {
        // the building moved the most stands for them, the lowest id among equals
        pads.moved
            .sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        let Some(&(first, moved, at)) = pads.moved.first() else {
            continue;
        };
        // the same limit for a landmark and for a building the user put: the kind is which of the two earths it is
        let limit = move_max_m(kind, kind);
        let what = earth_what(pads.landmark, pads.by_user);
        let message = if pads.moved.len() == 1 {
            one_pad(first, moved, limit, what)
        } else {
            many_pads(&pads.moved, limit, what)
        };
        found.push(told(Rule::BuildingPadAtLimit, first, at, message));
    }
    found
}

/// One finding for each category that no model of the install has, at the building of it with the lowest id
/// (design 6.10).
///
/// [`Category::Station`] and [`Category::Special`] get none: the game has stations, which wait for the railway work,
/// and a ruin that was no castle is given no model on purpose (design 6.2). Both stay in the report as `no_model`,
/// which is how their building was dropped.
fn categories_without_a_model(
    input: &FindingsInput<'_>,
    index: &BTreeMap<BuildingId, usize>,
) -> Vec<Found> {
    let mut of_category: BTreeMap<Category, Vec<(BuildingId, Point)>> = BTreeMap::new();
    for (id, reason) in &input.built.dropped {
        if *reason != DropReason::NoModel {
            continue;
        }
        let Some(&i) = index.get(id) else {
            continue;
        };
        let Some(category) = input.plan.categories.get(i).copied().flatten() else {
            continue;
        };
        if matches!(category, Category::Station | Category::Special) {
            continue;
        }
        let at = input
            .sites
            .get(i)
            .map_or((0.0, 0.0), |site| site.rect.centre);
        of_category.entry(category).or_default().push((*id, at));
    }
    let mut found = Vec::new();
    for (category, mut buildings) in of_category {
        buildings.sort_by_key(|(id, _)| *id);
        let Some(&(first, at)) = buildings.first() else {
            continue;
        };
        let named: Vec<String> = buildings
            .iter()
            .take(NAMED_IDS)
            .map(|(id, _)| name_of(*id))
            .collect();
        let rest = match buildings.len().checked_sub(NAMED_IDS) {
            Some(more @ 1..) => format!(" and {more} more"),
            _ => String::new(),
        };
        let count = match buildings.len() {
            1 => "One building".to_string(),
            n => format!("{n} buildings"),
        };
        let are = if buildings.len() == 1 { "is" } else { "are" };
        let clauses = no_model_clause(Some(category));
        found.push(told(
            Rule::BuildingCategoryWithoutModel,
            first,
            at,
            format!(
                "{count} of the category {} {are} dropped, as {clauses}: {}{rest}",
                category.id(),
                named.join(", ")
            ),
        ));
    }
    found
}

/// The buildings an edit gives a model that is in no archive (design 6.9): they are chosen anew.
fn models_missing(input: &FindingsInput<'_>, index: &BTreeMap<BuildingId, usize>) -> Vec<Found> {
    let mut found = Vec::new();
    for (id, model) in &input.user.missing {
        // a building that OpenStreetMap has no more is a warning of the build, not a finding: it has no place on the
        // map
        let Some(&i) = index.get(id) else {
            continue;
        };
        let Some(site) = input.sites.get(i) else {
            continue;
        };
        found.push(told(
            Rule::BuildingModelMissing,
            *id,
            site.rect.centre,
            format!(
                "The edit of {} names the model {model}, which is in no archive of the game or of the project's mods: \
                 the building is chosen anew",
                label(site)
            ),
        ));
    }
    found
}

/// The buildings the user put that stand with a step at a door or with a foundation in the air (design 6.9): they stand
/// where the user put them, and that is what the finding says.
fn steps_of_user_buildings(
    input: &FindingsInput<'_>,
    buildings: &BTreeMap<BuildingId, Vec<&PlacedBuilding>>,
) -> Vec<Found> {
    let mut ground_of: BTreeMap<BuildingId, Vec<String>> = BTreeMap::new();
    for (id, fault) in input.faults {
        if let Fault::Ground(ground) = fault {
            ground_of
                .entry(*id)
                .or_default()
                .push(ground_thing(*ground));
        }
    }
    let mut found = Vec::new();
    for (id, parts) in buildings {
        if !parts.iter().any(|part| part.by_user) {
            continue;
        }
        let step = parts.iter().map(|part| part.step_m).fold(0.0_f64, f64::max);
        let gap = parts.iter().map(|part| part.gap_m).fold(0.0_f64, f64::max);
        let ground = ground_of.remove(id).unwrap_or_default();
        // the same limits as the check of the ground of every building that stands (design 6.8)
        let step_told = step > STEP_M;
        let gap_told = gap > TOLERANCE_M;
        if !(step_told || gap_told || !ground.is_empty()) {
            continue;
        }
        let Some(part) = parts.first() else {
            continue;
        };
        let mut what = Vec::new();
        if step_told {
            what.push(format!("a step of {step:.2} m at a door"));
        }
        if gap_told {
            what.push(format!("a gap of {gap:.2} m under its foundation"));
        }
        what.extend(ground);
        found.push(told(
            Rule::BuildingStep,
            *id,
            part.at,
            format!(
                "The building {} ({}) has {}: it stands where the user put it, its ground shaped by as much as a \
                 landmark's earth goes",
                name_of(*id),
                part.model,
                what.join(", ")
            ),
        ));
    }
    found
}

/// What is wrong with the buildings that stand where the user did not put them: a bug of Náves (design 6.10). A
/// building the user put is told with other words, as no other check of the build looks at one.
fn checks(
    input: &FindingsInput<'_>,
    buildings: &BTreeMap<BuildingId, Vec<&PlacedBuilding>>,
) -> Vec<Found> {
    // the fault each building is told of: the first one that is no ground of a building the user put, which is a
    // `building_step`
    let mut first_of: BTreeMap<BuildingId, Fault> = BTreeMap::new();
    for (id, fault) in input.faults {
        let by_user = buildings
            .get(id)
            .is_some_and(|parts| parts.iter().any(|part| part.by_user));
        if by_user && matches!(fault, Fault::Ground(_)) {
            continue;
        }
        first_of.entry(*id).or_insert(*fault);
    }
    let mut found = Vec::new();
    for (id, fault) in &first_of {
        let Some(parts) = buildings.get(id) else {
            continue;
        };
        let Some(part) = parts.first() else {
            continue;
        };
        let what = fault_words(*fault);
        let message = if parts.iter().any(|part| part.by_user) {
            format!(
                "The building {} stands where the user put it, and there {what}; nothing of it is changed",
                name_of(*id)
            )
        } else {
            format!(
                "The building {} was placed wrong: {what}. That is a bug of Náves; please report it with the project",
                name_of(*id)
            )
        };
        found.push(told(Rule::BuildingCheck, *id, part.at, message));
    }
    found
}

/// What the build tells of its buildings (design 6.10), in the order of the rules and then of the building ids: one
/// finding a building, where the parts of a palace are one building, and one finding for the pads at their limit of each
/// kind of earth.
#[must_use]
pub fn findings(input: &FindingsInput<'_>) -> Vec<Violation> {
    let index: BTreeMap<BuildingId, usize> = input
        .sites
        .iter()
        .enumerate()
        .map(|(i, site)| (site.id, i))
        .collect();
    let buildings = standing(input.built);
    let mut found: Vec<Found> = Vec::new();
    found.extend(landmarks_dropped(input, &index));
    found.extend(no_free_entrances(input, &buildings));
    found.extend(pads_at_their_limit(input, &index, &buildings));
    found.extend(categories_without_a_model(input, &index));
    found.extend(models_missing(input, &index));
    found.extend(steps_of_user_buildings(input, &buildings));
    found.extend(checks(input, &buildings));
    found.sort_by_key(|(rule, id, _)| (*rule, *id));
    found
        .into_iter()
        .map(|(_, _, violation)| violation)
        .collect()
}
