// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Which buildings stand and as what, and what that does to the roads (design 6.4 to 6.6): the first of the two steps
//! of the stage, and a pure one.
//!
//! Every building of every group is chosen here: the members of a single or a farm all, and the members of a village or
//! a town by the density of their group ([`super::choose`]). A building the user put or wants back is chosen in every
//! group (design 6.9), and a wanted one counts like a landmark.
//!
//! The work follows the order of design 6.3 rule 4, because each step needs what the one before it left:
//!
//! (a) at a scale under 1:1 the net of every village and town ([`street_net`]) without the driveways of the streets that
//!     go, then the blocks too narrow for houses ([`narrow_blocks`]), which need only the streets, the houses read and
//!     the sides of the landmarks; (b) the sides of the streets as those rules leave them, and the choice of every village
//!     and town, with what it leaves of the budget handed out, so that a building that comes back keeps its road. At a
//!     scale under 1:1 a house belongs to a street that stays as far as the placing would move it, and an ordinary house
//!     without one is no candidate;
//! (c) the road rules that need the choice, in the order [`farm_roads`], [`driveways`], [`service_roads`],
//!     [`dead_ends`], [`apart_paths`] and [`few_paths`] ask for: the driveways are cut for the buildings that stay, the
//!     service roads go where nothing stays, and then the dead ends no building needs and the paths a place has too many
//!     of go; (d) the sides of the roads as those rules leave them, and [`settle`] once more for the sides that changed.
//!
//! [`vary`] comes last, over all the chosen ones, and may change a model only where the side of its street and the
//! budget of its group still hold it.
//!
//! Same input, same output: nothing here reads an order but that of the ids.

use std::collections::BTreeMap;

use super::choose::{Account, Candidate, GAP_M, built_up_m2, choose, front_m, settle};
use super::edits::{UserSite, UserSites};
use super::face::{centre_at, footprint};
use super::group::{Group, GroupKind, Role, groups, roles};
use super::models::{
    ModelSet, Standing, category, palace, provisional, tags_make_a_house, touching, vary, whole,
};
use super::network::{
    Landmark, MOVE_M, NetInput, PlaceNet, RoadChanges, Served, StreetClass, apart_paths, apply,
    at_lots, dead_ends, driveways, drop_paths_of_gone, exempt, farm_roads, few_paths,
    narrow_blocks, service_roads, street_net,
};
use super::place::Built;
use super::quarter::{QuarterInput, dress};
use super::read::{ReadSites, Site};
use super::sides::{Foot, SideId, at_road, feet, feet_within, side_lengths};
use super::stage::FOREIGN_SIDE_M;
use super::suit::{Suits, SuitsInput, suits};
use super::{BuildingId, BuildingModel, Category};
use crate::catalog::same_model;
use crate::climate::Climate;
use crate::features::Feature;
use crate::flat::{Point, Rect};
use crate::heightmap::Heightmap;
use crate::lot::LotArea;
use crate::project::{BuildingSettings, Scale};
use crate::roadnet::{RoadGraph, Stretch};

/// Where the user put a building, and as what (design 6.9).
#[derive(Debug, Clone, PartialEq)]
pub struct Put {
    /// Where the zero of its model stands, in map metres.
    pub at: Point,
    /// Its turn in radians clockwise from north.
    pub yaw: f64,
    /// The model, as the edit names it.
    pub model: String,
}

/// What [`plan`] needs: the buildings, the roads and the lots, the models, and what the user decided.
pub struct PlanInput<'a> {
    /// The buildings of OpenStreetMap, by id.
    pub sites: &'a ReadSites,
    /// The road network of the features, without the railways: the one of [`crate::roadnet::build_graph`].
    pub graph: &'a RoadGraph,
    /// The class of the way each stretch is made of ([`super::network::street_classes`]).
    pub classes: &'a BTreeMap<i64, StreetClass>,
    /// The ways and paths the graph is made of, for the driveways.
    pub features: &'a [Feature],
    /// The lots: no rule of the roads changes a road at one, and one it reaches keeps a service road.
    pub lots: &'a [LotArea],
    /// The models of the catalogue.
    pub models: &'a [BuildingModel],
    /// What the user decided of the buildings.
    pub user: &'a UserSites,
    /// The settings of the stage.
    pub settings: &'a BuildingSettings,
    /// The scale of the map.
    pub scale: &'a Scale,
    /// The side of a terrain cell, in map metres.
    pub cell_m: f64,
    /// The ground as the terrain data has it, before anything is built on it: what tells the mountains.
    pub terrain: Option<&'a Heightmap>,
    /// The climate of the map: the models made for another are not chosen.
    pub climate: Climate,
}

/// One building that is chosen, and what it is built as.
#[derive(Debug, Clone, PartialEq)]
pub struct Chosen<'a> {
    /// Its index into [`ReadSites::sites`].
    pub site: usize,
    /// Its index into [`BuildingPlan::groups`].
    pub group: usize,
    /// The part it plays in its group; [`Role::Landmark`] for a building the user wants back.
    pub role: Role,
    /// What it is used as ([`category`]).
    pub category: Category,
    /// The model, or the parts of a palace, it is built as. None only for a building the user put with a model that is
    /// no model of the catalogue: that one stands as the game's own object, on the ground as it is.
    pub built: Option<Built<'a>>,
    /// What the user put, when they put it: where it stands and as what.
    pub put: Option<Put>,
}

/// Why a building is not chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum DropReason {
    /// The density of its group leaves no place for it (design 6.4).
    Density,
    /// There was no room for it.
    NoRoom,
    /// Nowhere within its reach was ground that takes it.
    NoHeight,
    /// Neither its category nor a neighbouring one has a model.
    NoModel,
    /// The user took it away.
    UserDeleted,
}

impl DropReason {
    /// The name of the reason in the report and in a finding, as snake case.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Density => "density",
            Self::NoRoom => "no_room",
            Self::NoHeight => "no_height",
            Self::NoModel => "no_model",
            Self::UserDeleted => "user_deleted",
        }
    }

    /// Every reason, in the order of the report.
    pub const ALL: [DropReason; 5] = [
        Self::Density,
        Self::NoRoom,
        Self::NoHeight,
        Self::NoModel,
        Self::UserDeleted,
    ];
}

/// Which buildings stand, as what, and what that changes on the roads.
#[derive(Debug, Clone, PartialEq)]
pub struct BuildingPlan<'a> {
    /// One entry per site, in the order of [`ReadSites::sites`]: what is chosen of it, or nothing.
    pub chosen: Vec<Option<Chosen<'a>>>,
    /// The main buildings of the villages and towns that the density left out although they have a side of a street that
    /// stays, at a scale under 1:1: one of them may stand where a chosen one finds no place (design 6.7, rule 2). Each is
    /// in [`BuildingPlan::dropped`] too.
    pub reserve: Vec<Chosen<'a>>,
    /// The groups of the sites, as [`groups`] found them.
    pub groups: Vec<Group>,
    /// What the choice does to the roads.
    pub changes: RoadChanges,
    /// The buildings that are not chosen and why, by id.
    pub dropped: Vec<(BuildingId, DropReason)>,
    /// The part each site plays, in the order of [`ReadSites::sites`], with a building the user wants back counted as a
    /// landmark: what the findings and the report tell of a building that does not stand needs it too.
    pub roles: Vec<Role>,
    /// What each site would be built as, where the plan got that far, in the order of [`ReadSites::sites`]: `None` for
    /// a site it never asked (one that is gone).
    pub categories: Vec<Option<Category>>,
    /// What each site asks of a model, in the order of [`ReadSites::sites`]: what it is, where it stands, how high it may
    /// be and of which sets its house is.
    pub suits: Vec<Suits>,
    /// The side of the street each site belongs to as the plan leaves the roads, in the order of
    /// [`ReadSites::sites`], for the placing of the rows (design 6.7), and the side of the road that a single building or
    /// one of a farm stands at, if it stands at one in reality (design 6.7, rule 3).
    pub feet: Vec<Option<Foot>>,
    /// How long each side of every stretch of the roads is as the plan leaves them, in map metres: what the fronts and
    /// the gaps of the buildings of a side fit in (design 6.4, rule 5).
    pub side_len_m: BTreeMap<SideId, f64>,
    /// How many buildings of the villages and towns came back after the roads had changed (design 6.4, rule 8).
    pub raised: usize,
    /// What the villages and towns keep of their streets (design 6.6, rule 6); empty at 1:1 and above.
    pub streets: Vec<PlaceNet>,
    /// How many sites of the map [`vary`] gave another model (design 6.5, rule 5).
    pub varied: usize,
}

/// The group each site belongs to, in the order of the sites.
fn groups_of(sites: &[Site], groups: &[Group]) -> Vec<Option<usize>> {
    let mut found = vec![None; sites.len()];
    for (number, group) in groups.iter().enumerate() {
        for &site in &group.members {
            if let Some(slot) = found.get_mut(site) {
                *slot = Some(number);
            }
        }
    }
    found
}

/// The dwelling of one farm or one farmyard among `members`: the largest main building for which the flag changes the
/// category, ties going to the lower id. None where the farm or the farmyard has a main building that its own tags make
/// a house (design 6.5).
fn pick_dwelling(
    sites: &[Site],
    roles: &[Role],
    touches: &[bool],
    kind: GroupKind,
    members: &[usize],
    dwelling: &mut [bool],
) {
    let main: Vec<usize> = members
        .iter()
        .copied()
        .filter(|&i| roles.get(i) == Some(&Role::Main))
        .collect();
    // it has a house of its own: no other building becomes one
    let housed = main
        .iter()
        .filter_map(|&i| sites.get(i))
        .any(tags_make_a_house);
    if housed {
        return;
    }
    let of = |i: usize, first: bool| {
        sites
            .get(i)
            .map(|site| category(site, kind, Role::Main, first, touches.get(i) == Some(&true)))
    };
    let largest = main
        .iter()
        .copied()
        .filter(|&i| of(i, true) != of(i, false))
        .max_by(|&a, &b| {
            let area = |i: usize| sites.get(i).map_or(0.0, |site| site.area_m2);
            let id = |i: usize| sites.get(i).map(|site| site.id);
            // the largest wins; ties go to the lower id
            area(a).total_cmp(&area(b)).then_with(|| id(b).cmp(&id(a)))
        });
    if let Some(i) = largest
        && let Some(slot) = dwelling.get_mut(i)
    {
        *slot = true;
    }
}

/// The dwelling of every site (design 6.5, Ruling 67): one per farm group, and in every other group one per
/// `landuse=farmyard` area that holds main buildings, also in a town.
#[must_use]
fn dwellings(sites: &[Site], groups: &[Group], roles: &[Role], touches: &[bool]) -> Vec<bool> {
    let mut dwelling = vec![false; sites.len()];
    for group in groups {
        match group.kind {
            GroupKind::Farm => pick_dwelling(
                sites,
                roles,
                touches,
                group.kind,
                &group.members,
                &mut dwelling,
            ),
            GroupKind::Single | GroupKind::Village | GroupKind::Town => {
                let mut farmyards: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
                for &i in &group.members {
                    if let Some(number) = sites.get(i).and_then(|site| site.farmyard) {
                        farmyards.entry(number).or_default().push(i);
                    }
                }
                for members in farmyards.values() {
                    pick_dwelling(sites, roles, touches, group.kind, members, &mut dwelling);
                }
            }
        }
    }
    dwelling
}

/// The candidates of a village or a town (design 6.4): its main buildings, its landmarks and its outbuildings, each with
/// the outline of the model it would be built as.
///
/// A building the user wants back is a candidate that always stays, and one they put is a candidate that stands where
/// they put it and is no part of a row. A building that is gone, and one that no model of the catalogue fits, is no
/// candidate at all.
fn candidates<'a>(
    input: &PlanInput<'a>,
    sites: &[Site],
    group: &Group,
    roles: &[Role],
    built: &[Option<Built<'a>>],
    feet: &[Option<Foot>],
) -> Vec<Candidate> {
    let mut found: Vec<Candidate> = Vec::new();
    for &i in &group.members {
        let Some(site) = sites.get(i) else {
            continue;
        };
        let edited = input.user.by_id.get(&site.id);
        if edited == Some(&UserSite::Gone) {
            continue;
        }
        let role = roles.get(i).copied().unwrap_or(Role::Main);
        let put = matches!(edited, Some(UserSite::Put { .. }));
        // on a smaller map an ordinary house stands at a street that stays, or not at all
        if input.scale.horizontal < 1.0
            && role == Role::Main
            && edited.is_none()
            && feet.get(i).is_none_or(Option::is_none)
        {
            continue;
        }
        // what it stands as: where the user put it, with the model the edit names, or its provisional model
        let outline = if let Some(UserSite::Put {
            at,
            yaw,
            model: named,
        }) = edited
        {
            match input
                .models
                .iter()
                .find(|model| same_model(&model.path, named))
            {
                Some(model) => {
                    let centre = centre_at(&model.shape, *at, *yaw);
                    footprint(&model.shape, centre, *yaw)
                }
                // a model of the game that no archive of ours has: a square of the size the placing gives it
                None => Rect {
                    centre: *at,
                    along: (1.0, 0.0),
                    half: (FOREIGN_SIDE_M / 2.0, FOREIGN_SIDE_M / 2.0),
                },
            }
        } else {
            let Some(Some(one)) = built.get(i) else {
                continue;
            };
            let half = match one {
                Built::Model(model) => model.shape.rect.half,
                Built::Palace(parts) => {
                    let Some(rect) = whole(parts) else {
                        continue;
                    };
                    rect.half
                }
            };
            Rect {
                centre: site.rect.centre,
                along: site.rect.along,
                half,
            }
        };
        found.push(Candidate {
            site: i,
            role,
            wanted: put || edited == Some(&UserSite::Wanted),
            outline,
            front_m: front_m(&outline),
            // what the user put is no part of a row: it goes with the yard of its block
            foot: if put {
                None
            } else {
                feet.get(i).cloned().flatten()
            },
        });
    }
    found
}

/// Which buildings stand, as what, and what that changes on the roads (design 6.3 rule 4, 6.4 to 6.6).
#[must_use]
#[expect(
    clippy::too_many_lines,
    reason = "one pass over the sites, in the order the rules ask for"
)]
pub fn plan<'a>(input: &PlanInput<'a>) -> BuildingPlan<'a> {
    let sites = &input.sites.sites;
    let groups = groups(sites, input.scale);
    let found = groups_of(sites, &groups);
    let mut roles = roles(sites, &groups, input.scale);
    let touches = touching(sites, &groups, &roles, input.scale);
    let dwelling = dwellings(sites, &groups, &roles, &touches);
    // a building the user wants back counts like a landmark, in choosing and in placing
    for (i, role) in roles.iter_mut().enumerate() {
        if sites
            .get(i)
            .is_some_and(|site| input.user.by_id.get(&site.id) == Some(&UserSite::Wanted))
        {
            *role = Role::Landmark;
        }
    }
    let kinds: Vec<GroupKind> = (0..sites.len())
        .map(|i| {
            found
                .get(i)
                .copied()
                .flatten()
                .and_then(|g| groups.get(g))
                .map_or(GroupKind::Single, |g| g.kind)
        })
        .collect();
    let standing: Vec<Standing> = (0..sites.len())
        .map(|i| Standing {
            group: kinds.get(i).copied().unwrap_or(GroupKind::Single),
            role: roles.get(i).copied().unwrap_or(Role::Main),
        })
        .collect();
    let mut suits = suits(&SuitsInput {
        sites,
        standing: &standing,
        scale: input.scale,
        terrain: input.terrain,
    });
    let set = ModelSet::for_climate(input.models, input.climate);
    let categories: Vec<Option<Category>> = (sites.iter().enumerate())
        .map(|(i, site)| {
            found.get(i).copied().flatten()?;
            let standing = standing.get(i)?;
            Some(category(
                site,
                standing.group,
                standing.role,
                dwelling.get(i) == Some(&true),
                touches.get(i) == Some(&true),
            ))
        })
        .collect();
    dress(
        &QuarterInput {
            sites,
            groups: &groups,
            standing: &standing,
            categories: &categories,
            features: input.features,
            classes: input.classes,
            models: &set,
            scale: input.scale,
            terrain: input.terrain,
            climate: input.climate,
            seed: input.settings.seed,
        },
        &mut suits,
    );
    let mut chosen: Vec<Option<Chosen<'a>>> = vec![None; sites.len()];
    let mut dropped: Vec<(BuildingId, DropReason)> = Vec::new();
    let mut reserve: Vec<Chosen<'a>> = Vec::new();
    // the provisional model or the parts of a palace of every site, as design 6.5 chooses it before 6.4
    let mut built: Vec<Option<Built<'a>>> = vec![None; sites.len()];
    // the members of a village or a town: they are chosen below, with the roads as the plan leaves them
    let mut of_a_place: Vec<bool> = vec![false; sites.len()];
    for (i, site) in sites.iter().enumerate() {
        let Some(group) = found.get(i).copied().flatten() else {
            // `groups` covers every site, so a site of no group is none of ours
            continue;
        };
        let kind = kinds.get(i).copied().unwrap_or(GroupKind::Single);
        let role = standing.get(i).map_or(Role::Main, |s| s.role);
        let Some(wanted) = categories.get(i).copied().flatten() else {
            continue;
        };
        match input.user.by_id.get(&site.id) {
            Some(UserSite::Gone) => {
                dropped.push((site.id, DropReason::UserDeleted));
                continue;
            }
            Some(UserSite::Put {
                at,
                yaw,
                model: put_model,
            }) => {
                // a model of the catalogue stands as itself, in whatever spelling the edit names it; any other object
                // of the game stands on the ground as it is, and needs no model of ours
                let put = input
                    .models
                    .iter()
                    .find(|candidate| same_model(&candidate.path, put_model))
                    .map(Built::Model);
                if let Some(slot) = chosen.get_mut(i) {
                    *slot = Some(Chosen {
                        site: i,
                        group,
                        role,
                        category: wanted,
                        built: put,
                        put: Some(Put {
                            at: *at,
                            yaw: *yaw,
                            model: put_model.clone(),
                        }),
                    });
                }
                continue;
            }
            Some(UserSite::Wanted) | None => {}
        }
        let one = if wanted == Category::Palace {
            let parts = palace(site, input.scale, &set);
            (!parts.is_empty()).then_some(Built::Palace(parts))
        } else {
            provisional(
                site,
                wanted,
                standing.get(i).copied().unwrap_or(Standing {
                    group: kind,
                    role: Role::Main,
                }),
                suits.get(i).unwrap_or(&Suits::default()),
                &set,
                input.settings.seed,
            )
            .map(Built::Model)
        };
        if let Some(slot) = built.get_mut(i) {
            slot.clone_from(&one);
        }
        if matches!(kind, GroupKind::Village | GroupKind::Town) {
            match one {
                // no model of its category: it is no candidate of the choice either (design 6.5, rule 3)
                None => dropped.push((site.id, DropReason::NoModel)),
                Some(_) => {
                    if let Some(slot) = of_a_place.get_mut(i) {
                        *slot = true;
                    }
                }
            }
            continue;
        }
        // a member of a single or a farm is chosen, or it has no model
        match one {
            Some(one) => {
                if let Some(slot) = chosen.get_mut(i) {
                    *slot = Some(Chosen {
                        site: i,
                        group,
                        role,
                        category: wanted,
                        built: Some(one),
                        put: None,
                    });
                }
            }
            None => dropped.push((site.id, DropReason::NoModel)),
        }
    }

    // the rules of the roads, in the order design 6.3 rule 4 needs them
    let (untouched, near_a_lot) = (
        exempt(input.lots, input.cell_m),
        at_lots(input.lots, input.cell_m),
    );
    let mut changes = RoadChanges::default();
    // (a) the blocks too narrow for houses, which need only the streets and the sides of the landmarks
    let open = feet(sites, &groups, &roles, input.graph, input.scale);
    let landmarks: Vec<SideId> = open
        .iter()
        .zip(&roles)
        .filter(|(_, role)| **role == Role::Landmark)
        .filter_map(|(foot, _)| foot.as_ref().map(|foot| foot.side.clone()))
        .collect();
    // the same landmarks with their outlines, for what a path of rule 6.4 leads to
    let beside_landmarks: Vec<Landmark> = open
        .iter()
        .zip(&roles)
        .enumerate()
        .filter(|(_, (_, role))| **role == Role::Landmark)
        .filter_map(|(i, (foot, _))| {
            Some(Landmark {
                side: foot.as_ref()?.side.clone(),
                rect: sites.get(i)?.rect,
            })
        })
        .collect();
    let served_before = Served {
        sites,
        groups: &groups,
        chosen: &[],
        classes: input.classes,
        scale: input.scale,
    };
    // at a scale under 1:1 first the streets that stay in the villages and towns; nothing at 1:1 and above
    let net = street_net(
        &NetInput {
            graph: input.graph,
            sites,
            groups: &groups,
            roles: &roles,
            classes: input.classes,
            lots: input.lots,
            scale: input.scale,
        },
        &mut changes,
    );
    // the driveways of the streets that went go with them
    drop_paths_of_gone(
        input.graph,
        input.features,
        &served_before,
        input.lots,
        &mut changes,
    );
    // on the roads the net leaves: a street that went is no way round any more. What it found is for the report of a
    // build, not for the plan
    let _figures = narrow_blocks(
        &apply(input.graph, &changes),
        input.features,
        &served_before,
        input.lots,
        &landmarks,
        &untouched,
        &mut changes,
    );
    // a house whose street went belongs to the next one that stays, as far as the placing would move it
    let reach_m = if input.scale.horizontal < 1.0 {
        MOVE_M / input.scale.horizontal
    } else {
        0.0
    };

    // (b) the sides of the streets as (a) leaves them, and the choice of every village and town
    let after_narrow = apply(input.graph, &changes);
    let mut beside = feet_within(sites, &groups, &roles, &after_narrow, input.scale, reach_m);
    let mut side_len = side_lengths(&after_narrow);
    // what the handing out of (d) chose back
    let mut raised = 0_usize;
    let mut cands: Vec<Option<Vec<Candidate>>> = vec![None; groups.len()];
    let mut keeps: Vec<Option<Vec<bool>>> = vec![None; groups.len()];
    let mut budgets: Vec<f64> = vec![0.0; groups.len()];
    for (number, group) in groups.iter().enumerate() {
        if !matches!(group.kind, GroupKind::Village | GroupKind::Town) {
            continue;
        }
        let list = candidates(input, sites, group, &roles, &built, &beside);
        let ground = built_up_m2(sites, &group.members, &|_| false);
        let budget = input.settings.density * ground;
        let mut list_keeps = choose(&list, sites, budget, &side_len, GAP_M);
        // what the choice leaves of the budget is handed out before (c), so that a building that comes back keeps its
        // road and its driveway; (d) then has only what the roads of (c) change
        settle(&mut list_keeps, &list, sites, budget, &side_len, GAP_M);
        if let (Some(entry), Some(kept), Some(slot)) = (
            cands.get_mut(number),
            keeps.get_mut(number),
            budgets.get_mut(number),
        ) {
            *entry = Some(list);
            *kept = Some(list_keeps);
            *slot = budget;
        }
    }

    // (c) the roads and the driveways, with the buildings the choice keeps
    let mut stands: Vec<bool> = (0..sites.len())
        .map(|i| chosen.get(i).is_some_and(Option::is_some))
        .collect();
    for (number, list) in cands.iter().enumerate() {
        let Some(list) = list else { continue };
        let Some(kept) = keeps.get(number).and_then(Option::as_ref) else {
            continue;
        };
        for (at, cand) in list.iter().enumerate() {
            if kept.get(at) == Some(&true)
                && let Some(slot) = stands.get_mut(cand.site)
            {
                *slot = true;
            }
        }
    }
    let served = Served {
        sites,
        groups: &groups,
        chosen: &stands,
        classes: input.classes,
        scale: input.scale,
    };
    farm_roads(input.graph, &served, &untouched, &near_a_lot, &mut changes);
    driveways(input.features, &served, input.lots, &mut changes);
    service_roads(
        input.graph,
        input.features,
        &served,
        &|s: &Stretch| untouched(s) || net.streets.contains(&s.id),
        &mut changes,
    );
    // rules 6.3 to 6.5: the dead ends no chosen building needs, and the paths a place has too many of
    dead_ends(
        input.graph,
        input.features,
        &served,
        input.lots,
        &untouched,
        &near_a_lot,
        &beside_landmarks,
        &beside,
        &mut changes,
    );
    apart_paths(
        input.graph,
        input.features,
        &served,
        input.lots,
        &beside_landmarks,
        &mut changes,
    );
    few_paths(
        input.graph,
        input.features,
        &served,
        input.lots,
        &mut changes,
    );

    // (d) the sides as those rules leave them, and what the choice left of the budget handed out again
    let after_all = apply(input.graph, &changes);
    beside = feet_within(sites, &groups, &roles, &after_all, input.scale, reach_m);
    let small = at_road(
        sites,
        &groups,
        input.graph,
        &after_all,
        input.scale,
        reach_m,
    );
    for (slot, foot) in beside.iter_mut().zip(small) {
        // a building has a side as one of a place or as one outside of them, never both
        if foot.is_some() {
            *slot = foot;
        }
    }
    side_len = side_lengths(&after_all);
    for (number, group) in groups.iter().enumerate() {
        if !matches!(group.kind, GroupKind::Village | GroupKind::Town) {
            continue;
        }
        let (Some(before), Some(kept), Some(&budget)) = (
            cands.get_mut(number),
            keeps.get_mut(number),
            budgets.get(number),
        ) else {
            continue;
        };
        let list = candidates(input, sites, group, &roles, &built, &beside);
        // what (b) decided, by the building it decided for: the roads of (c) may take the last street of a building the
        // choice left out, so that it is no candidate any more, and the ones behind it in the list keep their own
        // decision rather than the one of a neighbour that went. A building the list did not hold at (b) starts as one
        // the budget has not weighed yet
        let was = kept.as_ref();
        let decided: BTreeMap<usize, bool> = before
            .as_ref()
            .map(|old| {
                old.iter()
                    .enumerate()
                    .map(|(at, cand)| {
                        let chosen = was.and_then(|keeps| keeps.get(at)).copied();
                        (cand.site, chosen.unwrap_or(true))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let before_settle: Vec<bool> = list
            .iter()
            .map(|cand| decided.get(&cand.site).copied().unwrap_or(true))
            .collect();
        let mut list_keeps = before_settle.clone();
        settle(&mut list_keeps, &list, sites, budget, &side_len, GAP_M);
        raised += list_keeps
            .iter()
            .zip(&before_settle)
            .filter(|&(kept, was)| *kept && !*was)
            .count();
        *kept = Some(list_keeps.clone());
        // what the choice and the handing out kept, and what they left out for the density
        for (at, cand) in list.iter().enumerate() {
            let Some(site) = sites.get(cand.site) else {
                continue;
            };
            // what the user put stands already
            if chosen.get(cand.site).is_some_and(Option::is_some) {
                continue;
            }
            let one = Chosen {
                site: cand.site,
                group: number,
                role: cand.role,
                category: categories
                    .get(cand.site)
                    .copied()
                    .flatten()
                    .unwrap_or(Category::House),
                built: built.get(cand.site).cloned().flatten(),
                put: None,
            };
            if list_keeps.get(at) == Some(&true) {
                if let Some(slot) = chosen.get_mut(cand.site) {
                    *slot = Some(one);
                }
            } else {
                dropped.push((site.id, DropReason::Density));
                if input.scale.horizontal < 1.0 && cand.role == Role::Main && cand.foot.is_some() {
                    reserve.push(one);
                }
            }
        }
        // a house without a street is no candidate, and goes for the density too
        for &i in &group.members {
            if let Some(site) = sites.get(i)
                && of_a_place.get(i) == Some(&true)
                && !list.iter().any(|cand| cand.site == i)
            {
                dropped.push((site.id, DropReason::Density));
            }
        }
        // `vary` keeps its account by the sides as they are now
        *before = Some(list);
    }
    // rule 5 of 6.5: the models of the chosen ones, where the side of their street and the budget of their group hold
    // them; a single, a farm and a building the user put keep theirs
    let mut accounts: Vec<Option<Account>> = (0..groups.len()).map(|_| None).collect();
    for (number, group) in groups.iter().enumerate() {
        if !matches!(group.kind, GroupKind::Village | GroupKind::Town) {
            continue;
        }
        let (Some(Some(list)), Some(kept), Some(&budget)) = (
            cands.get(number),
            keeps.get(number).and_then(Option::as_ref),
            budgets.get(number),
        ) else {
            continue;
        };
        if let Some(slot) = accounts.get_mut(number) {
            *slot = Some(Account::new(list, kept, &side_len, budget));
        }
    }
    let picked: Vec<(usize, &'a BuildingModel)> = chosen
        .iter()
        .enumerate()
        .filter_map(|(i, it)| match it {
            Some(Chosen {
                built: Some(Built::Model(model)),
                put: None,
                ..
            }) => Some((i, *model)),
            _ => None,
        })
        .collect();
    let varied = vary(
        &picked,
        sites,
        &standing,
        &suits,
        &set,
        input.settings.seed,
        &mut |site, _, other| {
            match found
                .get(site)
                .copied()
                .flatten()
                .and_then(|number| accounts.get_mut(number))
                .and_then(Option::as_mut)
            {
                Some(account) => account.holds(site, other),
                // a single and a farm take what fits them
                None => true,
            }
        },
    );
    let varied_count = picked
        .iter()
        .zip(&varied)
        .filter(|((_, was), now)| was.path != now.path)
        .count();
    for (&(i, _), model) in picked.iter().zip(varied) {
        if let Some(Some(entry)) = chosen.get_mut(i) {
            entry.built = Some(Built::Model(model));
        }
    }
    dropped.sort_by_key(|(id, _)| *id);
    BuildingPlan {
        chosen,
        reserve,
        groups,
        changes,
        dropped,
        roles,
        categories,
        suits,
        feet: beside,
        side_len_m: side_len,
        raised,
        streets: net.places,
        varied: varied_count,
    }
}
